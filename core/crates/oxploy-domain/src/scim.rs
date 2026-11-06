//! Pure SCIM 2.0 protocol types (cloud-gated handlers live in `oxploy-api`).
//!
//! Derived from public specifications only, per decision D-12:
//! RFC 7643 (SCIM Core Schema) for resource shapes and RFC 7644 (SCIM
//! Protocol) for the `/Users` request/response contract. The wire format is
//! camelCase because the RFCs define it that way (`userName`,
//! `totalResults`); this is an external protocol surface, deliberately
//! excepted from the house `snake_case` rule.
//!
//! Covered by the RFCs and implemented here:
//! - every resource carries its `schemas` URN (RFC 7643 §3.1),
//! - `ListResponse` envelope with `totalResults`, `startIndex`,
//!   `itemsPerPage` and `Resources` (RFC 7644 §3.4.2),
//! - the `userName eq "value"` filter subset of the filter grammar
//!   (RFC 7644 §3.4.2.2); anything outside the subset is an error the
//!   caller answers with 400, never a silently-widened match.

use serde::{Deserialize, Serialize};

/// Schema URN carried by every SCIM User resource (RFC 7643 §3.1).
pub const SCIM_USER_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:User";

/// Schema URN of the ListResponse envelope (RFC 7644 §3.4.2).
pub const SCIM_LIST_RESPONSE_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:ListResponse";

/// A SCIM User resource (RFC 7643 §4.1, minimal attribute set).
///
/// `id` is our internal user id; SCIM clients treat it as an opaque key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScimUser {
    /// Schema URNs identifying the resource's schema (always the User URN).
    pub schemas: Vec<String>,
    /// Server-assigned identifier; SCIM clients treat it as opaque.
    pub id: String,
    /// Unique identifier for the user, their email address here.
    #[serde(rename = "userName")]
    pub user_name: String,
    /// Whether the account is active (a banned user is inactive).
    pub active: bool,
    /// Human-readable name, omitted when the account has none.
    #[serde(rename = "displayName", skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Client-assigned identifier (RFC 7643 §3.1). Parsed on input so
    /// provisioning clients are not rejected; this server has no column to
    /// echo it back and matches users by `userName`.
    #[serde(rename = "externalId", default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
}

/// The `GET /Users` response envelope (RFC 7644 §3.4.2).
///
/// No server-side pagination is implemented, so `startIndex` is always 1
/// and `itemsPerPage` always equals `totalResults`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScimListResponse {
    /// Schema URN of the envelope.
    pub schemas: Vec<String>,
    /// Total number of matching results.
    #[serde(rename = "totalResults")]
    pub total_results: usize,
    /// 1-based index of the first returned result.
    #[serde(rename = "startIndex")]
    pub start_index: usize,
    /// Number of results returned per page.
    #[serde(rename = "itemsPerPage")]
    pub items_per_page: usize,
    /// The matching user resources.
    #[serde(rename = "Resources")]
    pub resources: Vec<ScimUser>,
}

/// A `POST /Users` request body.
///
/// Standard attributes provisioning clients send are typed; attributes
/// outside this minimal schema are rejected with 422 rather than silently
/// dropped — matching the house rule on unknown fields.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScimCreateUser {
    /// Unique identifier for the user (RFC 7644 §3.5.1, required).
    #[serde(rename = "userName")]
    pub user_name: String,
    /// Whether the account starts active; defaults to active.
    #[serde(default)]
    pub active: Option<bool>,
    /// Client-assigned identifier (see [`ScimUser::external_id`]).
    #[serde(rename = "externalId", default)]
    pub external_id: Option<String>,
    /// Human-readable name.
    #[serde(rename = "displayName", default)]
    pub display_name: Option<String>,
    /// Parsed for acceptance only; this server keeps no separate name
    /// columns beyond the account's own profile.
    #[serde(default)]
    pub name: Option<serde_json::Value>,
    /// Parsed for acceptance only; `userName` is the identifier.
    #[serde(default)]
    pub emails: Option<serde_json::Value>,
}

/// Why a `filter` expression was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unsupported SCIM filter (only userName eq \"...\" is implemented): {0}")]
pub struct UnsupportedFilter(pub String);

/// Parse the supported subset of the SCIM filter grammar
/// (RFC 7644 §3.4.2.2): `userName eq "value"`.
///
/// Attribute and operator names match case-insensitively, as the RFC
/// requires; surrounding whitespace is tolerated. `None` means "no filter".
///
/// # Errors
/// [`UnsupportedFilter`] for any other attribute, operator or shape; the
/// protocol answer is HTTP 400, never a wider or narrower match.
pub fn parse_user_name_filter(filter: &str) -> Result<Option<String>, UnsupportedFilter> {
    let trimmed = filter.trim();
    let refuse = || UnsupportedFilter(trimmed.to_owned());
    if trimmed.is_empty() {
        return Ok(None);
    }
    // Shape: <attribute> <op> "<value>", whitespace between tokens is free
    // (RFC 7644 §3.4.2.2). The value is a double-quoted string at the end.
    if !trimmed.ends_with('"') {
        return Err(refuse());
    }
    let close = trimmed.len() - 1;
    let Some(open) = trimmed[..close].rfind('"') else { return Err(refuse()) };
    let head = trimmed[..open].trim_end();
    let inner = &trimmed[open + 1..close];
    if inner.is_empty() {
        return Err(refuse());
    }
    let mut tokens = head.split_whitespace();
    match (tokens.next(), tokens.next(), tokens.next()) {
        (Some(attr), Some(op), None)
            if attr.eq_ignore_ascii_case("username") && op.eq_ignore_ascii_case("eq") =>
        {
            Ok(Some(inner.to_owned()))
        }
        _ => Err(refuse()),
    }
}

/// Does a user's `userName` satisfy a parsed filter? `userName` is
/// `caseExact: false` (RFC 7643 §7), so `eq` compares case-insensitively.
pub fn user_name_matches(user_name: &str, wanted: Option<&str>) -> bool {
    wanted.is_none_or(|w| user_name.eq_ignore_ascii_case(w))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn filter_parses_the_documented_form() {
        assert_eq!(
            parse_user_name_filter(r#"userName eq "alice@acme.com""#).unwrap(),
            Some("alice@acme.com".to_owned())
        );
    }

    #[test]
    fn filter_is_case_insensitive_in_names_and_tolerates_whitespace() {
        assert_eq!(
            parse_user_name_filter(r#"  USERNAME   EQ  "bob"  "#).unwrap(),
            Some("bob".to_owned())
        );
        assert_eq!(parse_user_name_filter("").unwrap(), None);
        assert_eq!(parse_user_name_filter("   ").unwrap(), None);
    }

    #[test]
    fn filter_rejects_everything_else() {
        for bad in [
            r#"userName co "a""#,
            r#"email eq "a@b.c""#,
            r#"userName ne "a""#,
            r#"userName eq alice"#,
            r#"userName eq """#,
            r#"userName sw "a" and active pr"#,
            "userName",
        ] {
            assert!(parse_user_name_filter(bad).is_err(), "filter should be refused: {bad}");
        }
    }

    #[test]
    fn user_name_eq_compares_case_insensitively() {
        assert!(user_name_matches("Alice@Acme.com", Some("alice@acme.com")));
        assert!(!user_name_matches("alice@acme.com", Some("bob@acme.com")));
        assert!(user_name_matches("anyone", None));
    }

    #[test]
    fn user_resource_carries_its_schema_urn_and_camel_case() {
        let u = ScimUser {
            schemas: vec![SCIM_USER_SCHEMA.to_owned()],
            id: "01J".into(),
            user_name: "u@acme.com".into(),
            active: true,
            display_name: Some("U".into()),
            external_id: None,
        };
        let v = serde_json::to_value(&u).unwrap();
        assert_eq!(v["schemas"][0], SCIM_USER_SCHEMA);
        assert_eq!(v["userName"], "u@acme.com");
        assert_eq!(v["displayName"], "U");
        assert!(v.get("externalId").is_none());
    }

    #[test]
    fn list_response_uses_the_rfc_field_names() {
        let resp = ScimListResponse {
            schemas: vec![SCIM_LIST_RESPONSE_SCHEMA.to_owned()],
            total_results: 2,
            start_index: 1,
            items_per_page: 2,
            resources: vec![],
        };
        let v = serde_json::to_value(&resp).unwrap();
        assert_eq!(v["totalResults"], 2);
        assert_eq!(v["startIndex"], 1);
        assert_eq!(v["itemsPerPage"], 2);
        assert!(v["Resources"].is_array());
        assert_eq!(v["schemas"][0], SCIM_LIST_RESPONSE_SCHEMA);
    }

    #[test]
    fn create_request_accepts_standard_provisioning_attributes() {
        let req: ScimCreateUser = serde_json::from_value(serde_json::json!({
            "userName": "dana@acme.com",
            "active": true,
            "externalId": "aaa111",
            "displayName": "Dana",
            "name": { "givenName": "Dana", "familyName": "Doe" },
            "emails": [{ "value": "dana@acme.com", "primary": true }]
        }))
        .unwrap();
        assert_eq!(req.user_name, "dana@acme.com");
        assert_eq!(req.active, Some(true));
        assert_eq!(req.external_id.as_deref(), Some("aaa111"));
        assert_eq!(req.display_name.as_deref(), Some("Dana"));
        assert!(req.name.is_some() && req.emails.is_some());
    }

    #[test]
    fn create_request_minimal_body() {
        let req: ScimCreateUser = serde_json::from_str(r#"{"userName":"u@acme.com"}"#).unwrap();
        assert_eq!(req.user_name, "u@acme.com");
        assert_eq!(req.active, None);
    }

    #[test]
    fn create_request_rejects_unknown_attributes() {
        let err =
            serde_json::from_str::<ScimCreateUser>(r#"{"userName":"u@acme.com","title":"CEO"}"#);
        assert!(err.is_err());
    }
}
