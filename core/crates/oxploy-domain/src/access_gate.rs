//! Access-gate decisions (P25.S03, EDG-005/EDG-006): who may pass a gate
//! put in front of an application, and what happens to everyone else.
//!
//! The gate itself (sessions, JWT verification) lives in the API router;
//! this module is the pure decision: a signed-in user on the allow-list
//! passes, a signed-in user off it is denied, anyone else is sent to
//! sign in. The allow-list holds emails (or `*@domain` patterns) and
//! group names.

use serde::{Deserialize, Serialize};

/// How a gate signs people in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateMode {
    /// The Oxploy panel sign-in (password, passkey, or one of the panel's
    /// SSO/OIDC providers): the panel session cookie is the credential,
    /// so an OIDC provider configured on the panel works here too.
    Panel,
    /// Cloudflare Access: the `Cf-Access-Jwt-Assertion` header of the
    /// request, verified against the team's JWKS.
    CloudflareAccess,
}

impl GateMode {
    /// The lowercase wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            GateMode::Panel => "panel",
            GateMode::CloudflareAccess => "cloudflare_access",
        }
    }

    /// Parse a wire name.
    #[must_use]
    pub fn parse(value: &str) -> Option<GateMode> {
        match value {
            "panel" => Some(GateMode::Panel),
            "cloudflare_access" => Some(GateMode::CloudflareAccess),
            _ => None,
        }
    }
}

/// A signed-in user, as the gate sees them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateUser {
    /// The user's email (or subject, when a provider sends none).
    pub email: String,
    /// The user's group names.
    pub groups: Vec<String>,
}

/// What the gate decides for one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateDecision {
    /// Let the request through.
    Allow,
    /// No usable sign-in: send the visitor to sign in.
    Login,
    /// Signed in, but not on the allow-list.
    Deny,
}

/// Whether `email` or `groups` satisfies an allow-list: an email entry
/// matches exactly (case-insensitively) or as a `*@domain` pattern; a
/// group entry matches any of the user's groups. An empty list allows
/// any signed-in user.
#[must_use]
pub fn user_allowed(allow_emails: &[String], allow_groups: &[String], user: &GateUser) -> bool {
    if allow_emails.is_empty() && allow_groups.is_empty() {
        return true;
    }
    let email = user.email.to_ascii_lowercase();
    let email_ok = allow_emails.iter().any(|entry| {
        let entry = entry.trim().to_ascii_lowercase();
        if let Some(domain) = entry.strip_prefix("*@") {
            email.rsplit('@').next().is_some_and(|d| d == domain)
        } else {
            email == entry
        }
    });
    let group_ok = allow_groups
        .iter()
        .any(|group| user.groups.iter().any(|g| g.eq_ignore_ascii_case(group.trim())));
    email_ok || group_ok
}

/// The gate's decision for a (maybe absent) signed-in user.
#[must_use]
pub fn decide_gate(
    allow_emails: &[String],
    allow_groups: &[String],
    user: Option<&GateUser>,
) -> GateDecision {
    match user {
        None => GateDecision::Login,
        Some(user) if user_allowed(allow_emails, allow_groups, user) => GateDecision::Allow,
        Some(_) => GateDecision::Deny,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(email: &str, groups: &[&str]) -> GateUser {
        GateUser {
            email: email.to_owned(),
            groups: groups.iter().map(|g| (*g).to_owned()).collect(),
        }
    }

    #[test]
    fn allow_list_rules() {
        let ada = user("Ada@Example.com", &["eng"]);
        assert!(user_allowed(&["ada@example.com".into()], &[], &ada));
        assert!(user_allowed(&["*@example.com".into()], &[], &ada));
        assert!(!user_allowed(&["bob@example.com".into()], &[], &ada));
        assert!(user_allowed(&[], &["eng".into()], &ada));
        assert!(!user_allowed(&[], &["ops".into()], &ada));
        // Either list can admit.
        assert!(user_allowed(&["x@y.z".into()], &["eng".into()], &ada));
        // An empty list admits any signed-in user.
        assert!(user_allowed(&[], &[], &ada));
    }

    #[test]
    fn decisions_split_login_deny_allow() {
        let emails = vec!["ada@example.com".to_owned()];
        assert_eq!(decide_gate(&emails, &[], None), GateDecision::Login);
        assert_eq!(
            decide_gate(&emails, &[], Some(&user("mallory@evil.io", &[]))),
            GateDecision::Deny
        );
        assert_eq!(
            decide_gate(&emails, &[], Some(&user("ada@example.com", &[]))),
            GateDecision::Allow
        );
    }

    #[test]
    fn modes_round_trip() {
        assert_eq!(GateMode::parse(GateMode::Panel.as_str()), Some(GateMode::Panel));
        assert_eq!(
            GateMode::parse(GateMode::CloudflareAccess.as_str()),
            Some(GateMode::CloudflareAccess)
        );
        assert_eq!(GateMode::parse("magic"), None);
    }
}
