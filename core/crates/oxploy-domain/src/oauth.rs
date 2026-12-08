//! Table-driven OAuth 2.0 / OIDC social sign-in provider registry (IAM-015).
//!
//! Defines the ten supported social OAuth providers (GitHub, Google, Azure,
//! Authentik, Clerk, Zitadel, GitLab, Bitbucket, Discord, Infomaniak), their
//! endpoint templates, per-provider validation rules, issuer scoping, and
//! strict email-verification checks used to prevent account takeover via
//! unverified addresses.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Strategy used to verify that an email address returned by a provider has
/// been attested by that provider before linking to an existing user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmailVerificationStrategy {
    /// Fetch GitHub's `/user/emails` endpoint and require `primary && verified`.
    GitHubEmails,
    /// Fetch Bitbucket's `/2.0/user/emails` endpoint and require `is_primary && is_confirmed`.
    BitbucketEmails,
    /// Standard OIDC `email_verified` boolean/string claim.
    OidcEmailVerified,
    /// Discord `/api/users/@me` `verified == true` claim.
    DiscordVerified,
    /// GitLab `/api/v4/user` non-empty `confirmed_at` timestamp (or `email_verified == true`).
    GitLabConfirmedAt,
    /// Microsoft Entra ID: explicit `email_verified == true`, or Graph `/v1.0/me`
    /// where `userPrincipalName` matches the selected email case-insensitively.
    AzureUpnOrVerified,
}

/// Static descriptor for a supported social OAuth provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OAuthProviderSpec {
    /// Canonical lowercase slug used in routes and database rows.
    pub id: &'static str,
    /// Human-readable display label.
    pub display_name: &'static str,
    /// Default authorization URL (may include `{tenant}` placeholder; empty if `requires_base_url`).
    pub default_authorize_url: &'static str,
    /// Default token exchange URL (may include `{tenant}` placeholder; empty if `requires_base_url`).
    pub default_token_url: &'static str,
    /// Default userinfo URL (empty if `requires_base_url`).
    pub default_userinfo_url: &'static str,
    /// Optional default secondary emails endpoint URL.
    pub default_emails_url: Option<&'static str>,
    /// Path appended to `base_url` when a custom or self-hosted `base_url` is configured.
    pub authorize_path: &'static str,
    /// Token path appended to `base_url`.
    pub token_path: &'static str,
    /// Userinfo path appended to `base_url`.
    pub userinfo_path: &'static str,
    /// Optional secondary emails path appended to `base_url`.
    pub emails_path: Option<&'static str>,
    /// Space-separated default OAuth scopes.
    pub default_scopes: &'static str,
    /// Whether `base_url` is required before the provider can be enabled.
    pub requires_base_url: bool,
    /// Whether `tenant` is required before the provider can be enabled.
    pub requires_tenant: bool,
    /// Whether `tenant` is used by this provider (Azure tenant or Google Workspace `hd`).
    pub supports_tenant: bool,
    /// Whether accounts are scoped to the configured `base_url` issuer.
    pub self_hostable: bool,
    /// Default base URL for self-hostable providers that also have a SaaS default.
    pub default_issuer_base_url: Option<&'static str>,
    /// Email verification strategy applied to userinfo / email responses.
    pub email_verification: EmailVerificationStrategy,
    /// Ordered JSON keys checked for the provider-scoped user identifier.
    pub user_id_keys: &'static [&'static str],
}

/// All ten built-in social OAuth providers (IAM-014 + IAM-015).
pub const OAUTH_PROVIDERS: &[OAuthProviderSpec] = &[
    OAuthProviderSpec {
        id: "github",
        display_name: "GitHub",
        default_authorize_url: "https://github.com/login/oauth/authorize",
        default_token_url: "https://github.com/login/oauth/access_token",
        default_userinfo_url: "https://api.github.com/user",
        default_emails_url: Some("https://api.github.com/user/emails"),
        authorize_path: "/login/oauth/authorize",
        token_path: "/login/oauth/access_token",
        userinfo_path: "/user",
        emails_path: Some("/user/emails"),
        default_scopes: "read:user user:email",
        requires_base_url: false,
        requires_tenant: false,
        supports_tenant: false,
        self_hostable: false,
        default_issuer_base_url: None,
        email_verification: EmailVerificationStrategy::GitHubEmails,
        user_id_keys: &["id", "sub"],
    },
    OAuthProviderSpec {
        id: "google",
        display_name: "Google",
        default_authorize_url: "https://accounts.google.com/o/oauth2/v2/auth",
        default_token_url: "https://oauth2.googleapis.com/token",
        default_userinfo_url: "https://openidconnect.googleapis.com/v1/userinfo",
        default_emails_url: None,
        authorize_path: "/o/oauth2/v2/auth",
        token_path: "/token",
        userinfo_path: "/v1/userinfo",
        emails_path: None,
        default_scopes: "openid email profile",
        requires_base_url: false,
        requires_tenant: false,
        supports_tenant: true,
        self_hostable: false,
        default_issuer_base_url: None,
        email_verification: EmailVerificationStrategy::OidcEmailVerified,
        user_id_keys: &["sub", "id"],
    },
    OAuthProviderSpec {
        id: "azure",
        display_name: "Microsoft Entra ID (Azure)",
        default_authorize_url: "https://login.microsoftonline.com/{tenant}/oauth2/v2.0/authorize",
        default_token_url: "https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token",
        default_userinfo_url: "https://graph.microsoft.com/v1.0/me",
        default_emails_url: None,
        authorize_path: "/{tenant}/oauth2/v2.0/authorize",
        token_path: "/{tenant}/oauth2/v2.0/token",
        userinfo_path: "/v1.0/me",
        emails_path: None,
        default_scopes: "openid profile email User.Read",
        requires_base_url: false,
        requires_tenant: true,
        supports_tenant: true,
        self_hostable: false,
        default_issuer_base_url: None,
        email_verification: EmailVerificationStrategy::AzureUpnOrVerified,
        user_id_keys: &["id", "sub", "oid"],
    },
    OAuthProviderSpec {
        id: "authentik",
        display_name: "Authentik",
        default_authorize_url: "",
        default_token_url: "",
        default_userinfo_url: "",
        default_emails_url: None,
        authorize_path: "/application/o/authorize/",
        token_path: "/application/o/token/",
        userinfo_path: "/application/o/userinfo/",
        emails_path: None,
        default_scopes: "openid email profile",
        requires_base_url: true,
        requires_tenant: false,
        supports_tenant: false,
        self_hostable: true,
        default_issuer_base_url: None,
        email_verification: EmailVerificationStrategy::OidcEmailVerified,
        user_id_keys: &["sub", "pk", "id"],
    },
    OAuthProviderSpec {
        id: "clerk",
        display_name: "Clerk",
        default_authorize_url: "",
        default_token_url: "",
        default_userinfo_url: "",
        default_emails_url: None,
        authorize_path: "/oauth/authorize",
        token_path: "/oauth/token",
        userinfo_path: "/oauth/userinfo",
        emails_path: None,
        default_scopes: "openid email profile",
        requires_base_url: true,
        requires_tenant: false,
        supports_tenant: false,
        self_hostable: true,
        default_issuer_base_url: None,
        email_verification: EmailVerificationStrategy::OidcEmailVerified,
        user_id_keys: &["sub", "user_id", "id"],
    },
    OAuthProviderSpec {
        id: "zitadel",
        display_name: "Zitadel",
        default_authorize_url: "",
        default_token_url: "",
        default_userinfo_url: "",
        default_emails_url: None,
        authorize_path: "/oauth/v2/authorize",
        token_path: "/oauth/v2/token",
        userinfo_path: "/oidc/v1/userinfo",
        emails_path: None,
        default_scopes: "openid email profile",
        requires_base_url: true,
        requires_tenant: false,
        supports_tenant: false,
        self_hostable: true,
        default_issuer_base_url: None,
        email_verification: EmailVerificationStrategy::OidcEmailVerified,
        user_id_keys: &["sub", "id"],
    },
    OAuthProviderSpec {
        id: "gitlab",
        display_name: "GitLab",
        default_authorize_url: "https://gitlab.com/oauth/authorize",
        default_token_url: "https://gitlab.com/oauth/token",
        default_userinfo_url: "https://gitlab.com/api/v4/user",
        default_emails_url: None,
        authorize_path: "/oauth/authorize",
        token_path: "/oauth/token",
        userinfo_path: "/api/v4/user",
        emails_path: None,
        default_scopes: "read_user",
        requires_base_url: false,
        requires_tenant: false,
        supports_tenant: false,
        self_hostable: true,
        default_issuer_base_url: Some("https://gitlab.com"),
        email_verification: EmailVerificationStrategy::GitLabConfirmedAt,
        user_id_keys: &["id", "sub"],
    },
    OAuthProviderSpec {
        id: "bitbucket",
        display_name: "Bitbucket",
        default_authorize_url: "https://bitbucket.org/site/oauth2/authorize",
        default_token_url: "https://bitbucket.org/site/oauth2/access_token",
        default_userinfo_url: "https://api.bitbucket.org/2.0/user",
        default_emails_url: Some("https://api.bitbucket.org/2.0/user/emails"),
        authorize_path: "/site/oauth2/authorize",
        token_path: "/site/oauth2/access_token",
        userinfo_path: "/2.0/user",
        emails_path: Some("/2.0/user/emails"),
        default_scopes: "account email",
        requires_base_url: false,
        requires_tenant: false,
        supports_tenant: false,
        self_hostable: false,
        default_issuer_base_url: None,
        email_verification: EmailVerificationStrategy::BitbucketEmails,
        user_id_keys: &["uuid", "account_id", "id", "sub"],
    },
    OAuthProviderSpec {
        id: "discord",
        display_name: "Discord",
        default_authorize_url: "https://discord.com/api/oauth2/authorize",
        default_token_url: "https://discord.com/api/oauth2/token",
        default_userinfo_url: "https://discord.com/api/users/@me",
        default_emails_url: None,
        authorize_path: "/api/oauth2/authorize",
        token_path: "/api/oauth2/token",
        userinfo_path: "/api/users/@me",
        emails_path: None,
        default_scopes: "identify email",
        requires_base_url: false,
        requires_tenant: false,
        supports_tenant: false,
        self_hostable: false,
        default_issuer_base_url: None,
        email_verification: EmailVerificationStrategy::DiscordVerified,
        user_id_keys: &["id", "sub"],
    },
    OAuthProviderSpec {
        id: "infomaniak",
        display_name: "Infomaniak",
        default_authorize_url: "https://login.infomaniak.com/authorize",
        default_token_url: "https://login.infomaniak.com/token",
        default_userinfo_url: "https://login.infomaniak.com/oauth2/userinfo",
        default_emails_url: None,
        authorize_path: "/authorize",
        token_path: "/token",
        userinfo_path: "/oauth2/userinfo",
        emails_path: None,
        default_scopes: "openid email profile",
        requires_base_url: false,
        requires_tenant: false,
        supports_tenant: false,
        self_hostable: false,
        default_issuer_base_url: None,
        email_verification: EmailVerificationStrategy::OidcEmailVerified,
        user_id_keys: &["sub", "id"],
    },
];

/// Azure multi-tenant endpoint aliases that share globally unique object IDs.
const AZURE_MULTI_TENANT_ENDPOINTS: &[&str] = &["common", "organizations", "consumers"];

/// Look up a built-in OAuth provider specification by slug (case-insensitive).
#[must_use]
pub fn find_oauth_provider(name: &str) -> Option<&'static OAuthProviderSpec> {
    OAUTH_PROVIDERS.iter().find(|p| p.id.eq_ignore_ascii_case(name))
}

/// Per-provider OAuth configuration serialized as JSON and stored encrypted at rest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthProviderConfig {
    /// OAuth application client ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// OAuth application client secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    /// Optional explicit callback URI override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirect_uri: Option<String>,
    /// Optional tenant ID (required for Azure; optional Workspace `hd` for Google).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
    /// Optional base URL (required for Authentik, Clerk, Zitadel; optional for self-hosted GitLab or custom endpoints).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Optional space-separated scopes override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scopes: Option<String>,
    /// Optional custom display label shown on the login screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_label: Option<String>,
}

/// Concrete resolved endpoint URLs and parameters for one OAuth flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedOAuthEndpoints {
    /// Authorization endpoint URL.
    pub authorize_url: String,
    /// Token exchange endpoint URL.
    pub token_url: String,
    /// Userinfo endpoint URL.
    pub userinfo_url: String,
    /// Optional secondary emails endpoint URL (GitHub, Bitbucket).
    pub emails_url: Option<String>,
    /// Space-separated scopes to request.
    pub scopes: String,
    /// Extra query parameters appended to the authorization URL (e.g. Google `hd`).
    pub extra_authorize_params: Vec<(String, String)>,
}

/// Configuration validation errors for OAuth provider settings.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum OAuthConfigError {
    /// A required field is missing or blank.
    #[error("OAuth provider '{provider}' requires '{field}'")]
    MissingRequiredField {
        /// Provider slug.
        provider: &'static str,
        /// Missing field name.
        field: &'static str,
    },
    /// The configured `base_url` is malformed.
    #[error("invalid base_url: {0}")]
    InvalidBaseUrl(String),
    /// The configured `tenant` contains disallowed characters.
    #[error("invalid tenant: {0}")]
    InvalidTenant(String),
    /// The configured `redirect_uri` is malformed or points to the wrong callback path.
    #[error("invalid redirect_uri: {0}")]
    InvalidRedirectUri(String),
}

/// Errors encountered when validating a provider's verified email address.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum OAuthEmailError {
    /// Provider did not return an email address or returned a malformed one.
    #[error("identity provider did not return a valid email address")]
    Missing,
    /// Provider returned an email that is not verified / confirmed.
    #[error("identity provider did not verify this email address")]
    Unverified,
    /// Caller must use the provider's secondary emails endpoint instead of raw userinfo.
    #[error("provider requires secondary emails endpoint verification")]
    RequiresEmailsEndpoint,
}

/// One entry of GitHub's `GET /user/emails` payload.
#[derive(Debug, Clone, Deserialize)]
pub struct GitHubEmailEntry {
    /// Email address.
    pub email: String,
    /// Whether this is the primary address.
    pub primary: Option<bool>,
    /// Whether GitHub has verified ownership of this address.
    pub verified: Option<bool>,
}

/// One entry inside Bitbucket's `GET /2.0/user/emails` `values` array.
#[derive(Debug, Clone, Deserialize)]
pub struct BitbucketEmailEntry {
    /// Email address.
    pub email: String,
    /// Whether this is the primary address.
    pub is_primary: Option<bool>,
    /// Whether Bitbucket has confirmed ownership of this address.
    pub is_confirmed: Option<bool>,
}

/// Bitbucket's `GET /2.0/user/emails` envelope.
#[derive(Debug, Clone, Deserialize)]
pub struct BitbucketEmailsResponse {
    /// Email entries returned by Bitbucket.
    #[serde(default)]
    pub values: Vec<BitbucketEmailEntry>,
}

/// Normalize and validate an OAuth provider `base_url`.
///
/// Requires an `http://` or `https://` scheme and non-empty host, rejects
/// embedded credentials, query strings, fragments, and whitespace, lowercases
/// scheme and host, drops default ports (`:443` for `https`, `:80` for `http`),
/// and trims trailing slashes.
///
/// # Errors
///
/// Returns [`OAuthConfigError::InvalidBaseUrl`] if the URL is malformed.
pub fn normalize_base_url(raw: &str) -> Result<String, OAuthConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(OAuthConfigError::InvalidBaseUrl("base_url must not be empty".into()));
    }
    if trimmed.len() > 2048 {
        return Err(OAuthConfigError::InvalidBaseUrl("base_url exceeds 2048 characters".into()));
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(OAuthConfigError::InvalidBaseUrl(
            "base_url must not contain whitespace or control characters".into(),
        ));
    }
    if trimmed.contains('?') || trimmed.contains('#') {
        return Err(OAuthConfigError::InvalidBaseUrl(
            "base_url must not contain query parameters or fragments".into(),
        ));
    }

    let (scheme, rest) = if let Some(r) =
        trimmed.strip_prefix("https://").or_else(|| strip_ascii_prefix(trimmed, "https://"))
    {
        ("https", r)
    } else if let Some(r) =
        trimmed.strip_prefix("http://").or_else(|| strip_ascii_prefix(trimmed, "http://"))
    {
        ("http", r)
    } else {
        return Err(OAuthConfigError::InvalidBaseUrl(
            "base_url must start with http:// or https://".into(),
        ));
    };

    let (authority, path) = rest.find('/').map_or((rest, ""), |idx| (&rest[..idx], &rest[idx..]));
    if authority.is_empty() || authority.contains('@') {
        return Err(OAuthConfigError::InvalidBaseUrl(
            "base_url must have a valid host without embedded credentials".into(),
        ));
    }

    let (host, port) = split_host_port(authority)?;
    let normalized_port = match (scheme, port) {
        ("https", Some(443)) | ("http", Some(80)) => None,
        (_, other) => other,
    };
    let normalized_path = path.trim_end_matches('/');

    let mut out = format!("{scheme}://{host}");
    if let Some(p) = normalized_port {
        let _ = write!(out, ":{p}");
    }
    out.push_str(normalized_path);
    Ok(out)
}

/// Validate a tenant / hosted-domain identifier.
///
/// # Errors
///
/// Returns [`OAuthConfigError::InvalidTenant`] if blank or containing unsafe path/URL characters.
pub fn validate_tenant(raw: &str) -> Result<String, OAuthConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 255 {
        return Err(OAuthConfigError::InvalidTenant("tenant must be 1..=255 characters".into()));
    }
    if trimmed.contains("..")
        || trimmed.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c, '/' | '\\' | '?' | '#' | '@' | '%' | '&')
        })
    {
        return Err(OAuthConfigError::InvalidTenant(
            "tenant contains disallowed characters".into(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validate an explicit callback `redirect_uri` for `provider`.
///
/// Requires `http://` or `https://` and a path ending with
/// `/api/v1/auth/oauth/{provider}/callback`.
///
/// # Errors
///
/// Returns [`OAuthConfigError::InvalidRedirectUri`] if malformed or mismatched.
pub fn validate_redirect_uri(provider: &str, raw: &str) -> Result<String, OAuthConfigError> {
    let normalized =
        normalize_base_url(raw).map_err(|e| OAuthConfigError::InvalidRedirectUri(e.to_string()))?;
    let expected_suffix = format!("/api/v1/auth/oauth/{}/callback", provider.to_ascii_lowercase());
    let path = normalized
        .split_once("://")
        .and_then(|(_, rest)| rest.find('/').map(|idx| &rest[idx..]))
        .unwrap_or("");
    if path != expected_suffix {
        return Err(OAuthConfigError::InvalidRedirectUri(format!(
            "redirect_uri path must be '{expected_suffix}'"
        )));
    }
    Ok(normalized)
}

/// Check whether a provider configuration has every required field and valid URLs
/// to be enabled for sign-in.
///
/// # Errors
///
/// Returns [`OAuthConfigError`] describing the first missing or invalid field.
pub fn validate_for_enable(
    spec: &OAuthProviderSpec,
    config: &OAuthProviderConfig,
) -> Result<(), OAuthConfigError> {
    if non_empty(config.client_id.as_deref()).is_none() {
        return Err(OAuthConfigError::MissingRequiredField {
            provider: spec.id,
            field: "client_id",
        });
    }
    if non_empty(config.client_secret.as_deref()).is_none() {
        return Err(OAuthConfigError::MissingRequiredField {
            provider: spec.id,
            field: "client_secret",
        });
    }
    if let Some(uri) = non_empty(config.redirect_uri.as_deref()) {
        validate_redirect_uri(spec.id, uri)?;
    }
    let _ = resolve_endpoints(spec, config)?;
    Ok(())
}

/// Validate optional fields of a saved (possibly disabled) provider configuration.
///
/// # Errors
///
/// Returns [`OAuthConfigError`] if any provided `base_url`, `tenant`, or `redirect_uri` is invalid.
pub fn validate_optional_fields(
    spec: &OAuthProviderSpec,
    config: &OAuthProviderConfig,
) -> Result<(), OAuthConfigError> {
    if let Some(base) = non_empty(config.base_url.as_deref()) {
        normalize_base_url(base)?;
    }
    if let Some(tenant) = non_empty(config.tenant.as_deref()) {
        validate_tenant(tenant)?;
    }
    if let Some(uri) = non_empty(config.redirect_uri.as_deref()) {
        validate_redirect_uri(spec.id, uri)?;
    }
    Ok(())
}

/// Resolve concrete authorize, token, userinfo, and optional emails endpoints
/// from the provider table entry and per-provider configuration.
///
/// # Errors
///
/// Returns [`OAuthConfigError`] if a required `base_url` or `tenant` is missing
/// or invalid.
pub fn resolve_endpoints(
    spec: &OAuthProviderSpec,
    config: &OAuthProviderConfig,
) -> Result<ResolvedOAuthEndpoints, OAuthConfigError> {
    let normalized_base = match non_empty(config.base_url.as_deref()) {
        Some(raw) => Some(normalize_base_url(raw)?),
        None if spec.requires_base_url => {
            return Err(OAuthConfigError::MissingRequiredField {
                provider: spec.id,
                field: "base_url",
            });
        }
        None => None,
    };

    let validated_tenant = match non_empty(config.tenant.as_deref()) {
        Some(raw) => Some(validate_tenant(raw)?),
        None if spec.requires_tenant => {
            return Err(OAuthConfigError::MissingRequiredField {
                provider: spec.id,
                field: "tenant",
            });
        }
        None => None,
    };

    let tenant_encoded = validated_tenant.as_deref().map_or_default(urlencode);

    let (authorize_url, token_url, userinfo_url, emails_url) = normalized_base.map_or_else(
        || {
            (
                spec.default_authorize_url.replace("{tenant}", &tenant_encoded),
                spec.default_token_url.replace("{tenant}", &tenant_encoded),
                spec.default_userinfo_url.replace("{tenant}", &tenant_encoded),
                spec.default_emails_url.map(|u| u.replace("{tenant}", &tenant_encoded)),
            )
        },
        |base| {
            (
                format!("{base}{}", spec.authorize_path.replace("{tenant}", &tenant_encoded)),
                format!("{base}{}", spec.token_path.replace("{tenant}", &tenant_encoded)),
                format!("{base}{}", spec.userinfo_path.replace("{tenant}", &tenant_encoded)),
                spec.emails_path
                    .map(|p| format!("{base}{}", p.replace("{tenant}", &tenant_encoded))),
            )
        },
    );

    let scopes = non_empty(config.scopes.as_deref()).unwrap_or(spec.default_scopes).to_owned();

    let mut extra_authorize_params = Vec::new();
    if spec.id == "google"
        && let Some(hd) = validated_tenant.as_deref()
        && hd != "*"
    {
        extra_authorize_params.push(("hd".to_owned(), hd.to_owned()));
    }

    Ok(ResolvedOAuthEndpoints {
        authorize_url,
        token_url,
        userinfo_url,
        emails_url,
        scopes,
        extra_authorize_params,
    })
}

/// Build the provider authorization redirect URL with RFC 3986 percent-encoding.
#[must_use]
pub fn build_authorize_url(
    endpoints: &ResolvedOAuthEndpoints,
    client_id: &str,
    redirect_uri: &str,
    state: &str,
) -> String {
    let sep = if endpoints.authorize_url.contains('?') { '&' } else { '?' };
    let mut url = format!(
        "{}{sep}client_id={}&redirect_uri={}&response_type=code&state={}",
        endpoints.authorize_url,
        urlencode(client_id),
        urlencode(redirect_uri),
        urlencode(state),
    );
    if !endpoints.scopes.trim().is_empty() {
        url.push_str("&scope=");
        url.push_str(&urlencode(&endpoints.scopes));
    }
    for (k, v) in &endpoints.extra_authorize_params {
        url.push('&');
        url.push_str(&urlencode(k));
        url.push('=');
        url.push_str(&urlencode(v));
    }
    url
}

/// Compute the stable `account.provider_id` key for an OAuth identity.
///
/// Self-hostable providers (`authentik`, `clerk`, `zitadel`, `gitlab`) include
/// their normalized base URL, and single-tenant Azure includes the tenant, so
/// changing a provider instance cannot collide with subject IDs from a
/// different identity provider. Single-instance SaaS providers keep the compact
/// `oauth:{provider}:{user_id}` format for backwards compatibility.
#[must_use]
pub fn identity_key(
    spec: &OAuthProviderSpec,
    config: &OAuthProviderConfig,
    provider_user_id: &str,
) -> String {
    if spec.self_hostable {
        let issuer = non_empty(config.base_url.as_deref())
            .and_then(|raw| normalize_base_url(raw).ok())
            .or_else(|| spec.default_issuer_base_url.map(str::to_owned))
            .unwrap_or_else(|| spec.id.to_owned());
        return format!("oauth:{}:{issuer}:{provider_user_id}", spec.id);
    }

    if spec.id == "azure" {
        let tenant = non_empty(config.tenant.as_deref()).map(str::to_ascii_lowercase);
        if let Some(t) = tenant
            && !AZURE_MULTI_TENANT_ENDPOINTS.contains(&t.as_str())
        {
            return format!("oauth:azure:{t}:{provider_user_id}");
        }
        return format!("oauth:azure:{provider_user_id}");
    }

    format!("oauth:{}:{provider_user_id}", spec.id)
}

/// Extract the provider-scoped user identifier from a userinfo JSON payload.
#[must_use]
pub fn extract_provider_user_id(
    spec: &OAuthProviderSpec,
    raw_userinfo: &serde_json::Value,
) -> Option<String> {
    extract_user_id_from_object(spec.user_id_keys, raw_userinfo).or_else(|| {
        raw_userinfo
            .get("data")
            .and_then(|inner| extract_user_id_from_object(spec.user_id_keys, inner))
    })
}

/// Check whether a Google userinfo `hd` claim satisfies the configured
/// Workspace domain (`tenant`).
///
/// An unset/empty `tenant` allows all Google accounts, `"*"` allows any
/// Workspace domain, and any other value requires an exact case-insensitive
/// match on `hd`.
#[must_use]
pub fn google_workspace_allowed(
    configured_tenant: Option<&str>,
    raw_userinfo: &serde_json::Value,
) -> bool {
    let Some(expected) = non_empty(configured_tenant) else {
        return true;
    };
    let Some(hd) = raw_userinfo.get("hd").and_then(|v| v.as_str()).map(str::trim) else {
        return false;
    };
    if hd.is_empty() {
        return false;
    }
    expected == "*" || hd.eq_ignore_ascii_case(expected)
}

/// Parse an OIDC-style boolean claim (`true` or `"true"`).
#[must_use]
pub fn claim_is_true(value: Option<&serde_json::Value>) -> bool {
    match value {
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::String(s)) => s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// Parse an explicitly false OIDC-style boolean claim (`false` or `"false"`).
#[must_use]
pub fn claim_is_explicitly_false(value: Option<&serde_json::Value>) -> bool {
    match value {
        Some(serde_json::Value::Bool(false)) => true,
        Some(serde_json::Value::String(s)) => s.eq_ignore_ascii_case("false"),
        _ => false,
    }
}

/// Extract and verify an email address directly from a userinfo JSON payload.
///
/// # Errors
///
/// - [`OAuthEmailError::RequiresEmailsEndpoint`] for providers whose
///   verification comes from a secondary emails API (GitHub, Bitbucket).
/// - [`OAuthEmailError::Unverified`] when the provider has not verified the email.
/// - [`OAuthEmailError::Missing`] when no valid email address is present.
pub fn extract_verified_email_from_userinfo(
    spec: &OAuthProviderSpec,
    raw_userinfo: &serde_json::Value,
) -> Result<String, OAuthEmailError> {
    let claims = match raw_userinfo.get("data") {
        Some(data @ serde_json::Value::Object(_)) if raw_userinfo.get("email").is_none() => data,
        _ => raw_userinfo,
    };

    match spec.email_verification {
        EmailVerificationStrategy::GitHubEmails | EmailVerificationStrategy::BitbucketEmails => {
            Err(OAuthEmailError::RequiresEmailsEndpoint)
        }
        EmailVerificationStrategy::OidcEmailVerified => {
            if !claim_is_true(claims.get("email_verified")) {
                return Err(OAuthEmailError::Unverified);
            }
            extract_normalized_email(claims.get("email"))
        }
        EmailVerificationStrategy::DiscordVerified => {
            if !claim_is_true(claims.get("verified")) {
                return Err(OAuthEmailError::Unverified);
            }
            extract_normalized_email(claims.get("email"))
        }
        EmailVerificationStrategy::GitLabConfirmedAt => {
            if claim_is_explicitly_false(claims.get("email_verified")) {
                return Err(OAuthEmailError::Unverified);
            }
            let confirmed = claims
                .get("confirmed_at")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty())
                || claim_is_true(claims.get("email_verified"));
            if !confirmed {
                return Err(OAuthEmailError::Unverified);
            }
            extract_normalized_email(claims.get("email"))
        }
        EmailVerificationStrategy::AzureUpnOrVerified => {
            if claim_is_explicitly_false(claims.get("email_verified")) {
                return Err(OAuthEmailError::Unverified);
            }
            if claim_is_true(claims.get("email_verified")) {
                return extract_normalized_email(
                    claims
                        .get("email")
                        .or_else(|| claims.get("mail"))
                        .or_else(|| claims.get("userPrincipalName")),
                );
            }

            // Microsoft Graph `/v1.0/me` has no `email_verified` flag; Entra ID
            // only issues a `userPrincipalName` in a tenant-verified domain.
            // If `mail` is present and differs from `userPrincipalName`, refuse
            // to trust the unverified `mail` attribute.
            let upn = claims
                .get("userPrincipalName")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mail = claims
                .get("mail")
                .or_else(|| claims.get("email"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());

            match (upn, mail) {
                (Some(upn), Some(mail)) if upn.eq_ignore_ascii_case(mail) => normalize_email(upn),
                (Some(upn), None) => normalize_email(upn),
                (Some(_) | None, Some(_)) => Err(OAuthEmailError::Unverified),
                (None, None) => Err(OAuthEmailError::Missing),
            }
        }
    }
}

/// Pick the primary AND verified address from GitHub's `/user/emails` list.
#[must_use]
pub fn pick_primary_verified_github_email(entries: &[GitHubEmailEntry]) -> Option<String> {
    entries
        .iter()
        .find(|e| e.primary.unwrap_or(false) && e.verified.unwrap_or(false))
        .and_then(|e| normalize_email(&e.email).ok())
}

/// Pick the primary AND confirmed address from Bitbucket's `/2.0/user/emails` payload.
#[must_use]
pub fn pick_primary_verified_bitbucket_email(payload: &BitbucketEmailsResponse) -> Option<String> {
    payload
        .values
        .iter()
        .find(|e| e.is_primary.unwrap_or(false) && e.is_confirmed.unwrap_or(false))
        .and_then(|e| normalize_email(&e.email).ok())
}

/// Percent-encode a query or path component using the RFC 3986 unreserved set.
#[must_use]
pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn strip_ascii_prefix<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) { s.get(prefix.len()..) } else { None }
}

fn split_host_port(authority: &str) -> Result<(String, Option<u16>), OAuthConfigError> {
    if let Some(rest) = authority.strip_prefix('[') {
        let Some((host, tail)) = rest.split_once(']') else {
            return Err(OAuthConfigError::InvalidBaseUrl("unterminated IPv6 host".into()));
        };
        if host.is_empty() {
            return Err(OAuthConfigError::InvalidBaseUrl("empty host".into()));
        }
        let port = if tail.is_empty() {
            None
        } else if let Some(p) = tail.strip_prefix(':') {
            Some(
                p.parse::<u16>()
                    .map_err(|_| OAuthConfigError::InvalidBaseUrl("invalid port".into()))?,
            )
        } else {
            return Err(OAuthConfigError::InvalidBaseUrl("invalid host/port syntax".into()));
        };
        return Ok((format!("[{}]", host.to_ascii_lowercase()), port));
    }

    match authority.rsplit_once(':') {
        Some((host, port_str)) if !host.is_empty() => {
            let port = port_str
                .parse::<u16>()
                .map_err(|_| OAuthConfigError::InvalidBaseUrl("invalid port".into()))?;
            Ok((host.to_ascii_lowercase(), Some(port)))
        }
        _ => {
            if authority.is_empty() {
                return Err(OAuthConfigError::InvalidBaseUrl("empty host".into()));
            }
            Ok((authority.to_ascii_lowercase(), None))
        }
    }
}

fn extract_user_id_from_object(keys: &[&str], value: &serde_json::Value) -> Option<String> {
    for key in keys {
        match value.get(*key) {
            Some(serde_json::Value::String(s)) => {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
            Some(serde_json::Value::Number(n)) => return Some(n.to_string()),
            _ => {}
        }
    }
    None
}

fn extract_normalized_email(value: Option<&serde_json::Value>) -> Result<String, OAuthEmailError> {
    let raw = value.and_then(|v| v.as_str()).ok_or(OAuthEmailError::Missing)?;
    normalize_email(raw)
}

fn normalize_email(raw: &str) -> Result<String, OAuthEmailError> {
    let normalized = raw.trim().to_ascii_lowercase();
    let Some((local, domain)) = normalized.split_once('@') else {
        return Err(OAuthEmailError::Missing);
    };
    if local.is_empty()
        || domain.is_empty()
        || !domain.contains('.')
        || normalized.contains(char::is_whitespace)
    {
        return Err(OAuthEmailError::Missing);
    }
    Ok(normalized)
}
