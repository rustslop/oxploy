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

/// Schema URN carried by every SCIM Group resource (RFC 7643 §4.2).
pub const SCIM_GROUP_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:Group";

/// Schema URN of the ListResponse envelope (RFC 7644 §3.4.2).
pub const SCIM_LIST_RESPONSE_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:ListResponse";

/// Schema URN of a PATCH request body (RFC 7644 §3.5.2).
pub const SCIM_PATCH_OP_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:PatchOp";

/// Server default page size for list responses. RFC 7644 §3.4.2.4 lets a
/// server choose a default when the client sends no `count`; 100 matches
/// the scale of one organization's provisioned users here.
pub const SCIM_DEFAULT_PAGE_SIZE: usize = 100;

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

/// The `GET /Users`/`GET /Groups` response envelope (RFC 7644 §3.4.2).
///
/// `totalResults` is the whole match count, `startIndex` the effective
/// 1-based index of the first returned row and `itemsPerPage` how many rows
/// this page carries (§3.4.2.4 Table 7); see [`paginate`].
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

/// A SCIM Group resource (RFC 7643 §4.2). This server maps a Group onto an
/// organization role: `id` and `displayName` are the role name, and
/// `members` are the organization's member rows holding that role.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScimGroup {
    /// Schema URNs identifying the resource's schema (always the Group URN).
    pub schemas: Vec<String>,
    /// The role this group grants (the SCIM client treats it as opaque).
    pub id: String,
    /// Human-readable group name — the role name, identical to `id` here.
    #[serde(rename = "displayName")]
    pub display_name: String,
    /// Group members; `value` carries the SCIM User `id` (RFC 7643 §4.2).
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub members: Vec<ScimGroupMember>,
}

/// One entry of a Group's `members` multi-valued attribute
/// (RFC 7643 §4.2): `value` is the referenced resource's id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScimGroupMember {
    /// The member's SCIM User `id`.
    pub value: String,
    /// Human-readable label for the member, omitted when there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
}

/// The `GET /Groups` response envelope (RFC 7644 §3.4.2); field semantics
/// mirror [`ScimListResponse`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScimGroupListResponse {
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
    /// The matching group resources.
    #[serde(rename = "Resources")]
    pub resources: Vec<ScimGroup>,
}

/// A `POST /Groups` request body (RFC 7644 §3.3).
///
/// `displayName` selects the role this group grants; members listed in
/// the body join (or move to) that role. The optional `schemas` array is
/// accepted per RFC 7644 §3.3.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScimCreateGroup {
    /// Accepted and ignored; requests may carry their schema URNs.
    #[serde(default)]
    pub schemas: Option<Vec<String>>,
    /// The role this group grants (required, RFC 7643 §4.2).
    #[serde(rename = "displayName")]
    pub display_name: String,
    /// Initial members of the group.
    #[serde(default)]
    pub members: Vec<ScimGroupMember>,
}

/// One page of a list response, computed by [`paginate`].
#[derive(Debug, Clone, PartialEq)]
pub struct ScimPage<T> {
    /// Total number of matching results (RFC 7644 §3.4.2.4 Table 7).
    pub total_results: usize,
    /// Effective 1-based index of the first returned row.
    pub start_index: usize,
    /// Number of rows this page actually carries.
    pub items_per_page: usize,
    /// The rows on this page.
    pub items: Vec<T>,
}

/// Apply RFC 7644 §3.4.2.4 pagination to a full result set.
///
/// `start_index`/`count` come straight from the query string, so they are
/// parsed as `i64` to keep negative inputs reachable (the RFC defines what
/// to do with them rather than rejecting them): a `startIndex` below 1 is
/// read as 1, a negative `count` is read as 0, a `count` of 0 returns no
/// resources at all (only `totalResults`), and an omitted `count` uses
/// [`SCIM_DEFAULT_PAGE_SIZE`]. The server MAY return fewer rows than
/// requested, which happens naturally at the end of the set.
#[must_use]
pub fn paginate<T>(items: Vec<T>, start_index: Option<i64>, count: Option<i64>) -> ScimPage<T> {
    let total_results = items.len();
    let start = match start_index {
        Some(n) if n > 1 => usize::try_from(n).unwrap_or(usize::MAX),
        _ => 1,
    };
    let take = match count {
        Some(n) if n > 0 => usize::try_from(n).unwrap_or(usize::MAX),
        Some(_) => 0, // 0 and negatives: no resources, totals only
        None => SCIM_DEFAULT_PAGE_SIZE,
    };
    let items = items.into_iter().skip(start - 1).take(take).collect::<Vec<_>>();
    let items_per_page = items.len();
    ScimPage { total_results, start_index: start, items_per_page, items }
}

/// The operation verb of a PATCH request (RFC 7644 §3.5.2); values are
/// case-insensitive on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScimPatchOperationType {
    /// Add (or replace) the value(s) at `path`.
    #[serde(alias = "Add", alias = "ADD")]
    Add,
    /// Remove the value(s) at `path`.
    #[serde(alias = "Remove", alias = "REMOVE")]
    Remove,
    /// Replace the value(s) at `path`.
    #[serde(alias = "Replace", alias = "REPLACE")]
    Replace,
}

/// One entry of a PATCH request's `Operations` array (RFC 7644 §3.5.2).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScimPatchOperation {
    /// The verb: `add`, `remove` or `replace` (case-insensitive).
    pub op: ScimPatchOperationType,
    /// Attribute path the operation targets.
    #[serde(default)]
    pub path: Option<String>,
    /// The value(s) to apply.
    #[serde(default)]
    pub value: Option<serde_json::Value>,
}

/// A `PATCH /Groups/{id}` request body (RFC 7644 §3.5.2).
///
/// The parsed shape only; which operation/path/value subsets a resource
/// supports is the handler's call (this server supports the `members`
/// subset on Groups and refuses the rest with 400, never a fake success).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScimPatch {
    /// The PatchOp schema URN; accepted and unchecked.
    #[serde(default)]
    pub schemas: Option<Vec<String>>,
    /// The operations to apply, in order.
    #[serde(rename = "Operations")]
    pub operations: Vec<ScimPatchOperation>,
}

/// A `POST /Users` request body.
///
/// Standard attributes provisioning clients send are typed; attributes
/// outside this minimal schema are rejected with 422 rather than silently
/// dropped — matching the house rule on unknown fields.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScimCreateUser {
    /// Accepted and ignored; requests may carry their schema URNs
    /// (RFC 7644 §3.3), and rejecting them would refuse real clients.
    #[serde(default)]
    pub schemas: Option<Vec<String>>,
    /// The resource's own id. Only a `PUT /Users/{id}` body carries it;
    /// `id` is readOnly (RFC 7643 §5.2), so it is accepted and ignored —
    /// the path names the resource.
    #[serde(default)]
    pub id: Option<String>,
    /// Unique identifier for the user (RFC 7644 §3.5.1, required). This
    /// server stores it as the account's email address, so the create
    /// handler validates it like one (email format, 1-255 characters).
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
#[allow(clippy::unwrap_used)]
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

    #[test]
    fn create_request_accepts_the_schemas_urn_array() {
        let req: ScimCreateUser = serde_json::from_value(serde_json::json!({
            "schemas": ["urn:ietf:params:scim:schemas:core:2.0:User"],
            "userName": "u@acme.com"
        }))
        .unwrap();
        assert_eq!(req.user_name, "u@acme.com");
    }

    #[test]
    fn group_resource_uses_the_rfc_field_names() {
        let g = ScimGroup {
            schemas: vec![SCIM_GROUP_SCHEMA.to_owned()],
            id: "admin".into(),
            display_name: "admin".into(),
            members: vec![ScimGroupMember { value: "01J".into(), display: Some("A B".into()) }],
        };
        let v = serde_json::to_value(&g).unwrap();
        assert_eq!(v["schemas"][0], SCIM_GROUP_SCHEMA);
        assert_eq!(v["displayName"], "admin");
        assert_eq!(v["members"][0]["value"], "01J");
        assert_eq!(v["members"][0]["display"], "A B");
    }

    #[test]
    fn group_request_parses_members_and_schemas() {
        let req: ScimCreateGroup = serde_json::from_value(serde_json::json!({
            "schemas": ["urn:ietf:params:scim:schemas:core:2.0:Group"],
            "displayName": "admin",
            "members": [{"value": "01J", "display": "A"}]
        }))
        .unwrap();
        assert_eq!(req.display_name, "admin");
        assert_eq!(req.members.len(), 1);
        assert_eq!(req.members[0].value, "01J");
    }

    #[test]
    fn pagination_defaults_return_everything_from_index_one() {
        let page = paginate(vec![1, 2, 3], None, None);
        assert_eq!((page.total_results, page.start_index, page.items_per_page), (3, 1, 3));
        assert_eq!(page.items, vec![1, 2, 3]);
    }

    #[test]
    fn pagination_count_zero_and_negative_return_no_resources() {
        for count in [0, -1] {
            let page = paginate(vec![1, 2, 3], None, Some(count));
            assert_eq!(page.total_results, 3, "count={count}");
            assert!(page.items.is_empty(), "count={count}");
            assert_eq!(page.items_per_page, 0, "count={count}");
        }
    }

    #[test]
    fn pagination_windows_and_short_tail_pages() {
        let page = paginate(vec![1, 2, 3, 4, 5], Some(2), Some(2));
        assert_eq!(page.items, vec![2, 3]);
        assert_eq!(page.total_results, 5);
        assert_eq!(page.start_index, 2);
        assert_eq!(page.items_per_page, 2);

        let tail = paginate(vec![1, 2, 3, 4, 5], Some(4), Some(2));
        assert_eq!(tail.items, vec![4, 5]);
        assert_eq!(tail.items_per_page, 2);

        let beyond = paginate(vec![1, 2, 3], Some(99), None);
        assert_eq!(beyond.items, Vec::<i32>::new());
        assert_eq!(beyond.total_results, 3);
    }

    #[test]
    fn pagination_start_index_below_one_is_read_as_one() {
        let page = paginate(vec![1, 2, 3], Some(0), Some(2));
        assert_eq!(page.start_index, 1);
        assert_eq!(page.items, vec![1, 2]);
        assert_eq!(paginate(vec![1, 2, 3], Some(-3), None).start_index, 1);
    }

    #[test]
    fn patch_parses_case_insensitive_ops_and_the_operations_key() {
        let p: ScimPatch = serde_json::from_value(serde_json::json!({
            "schemas": ["urn:ietf:params:scim:api:messages:2.0:PatchOp"],
            "Operations": [
                {"op": "Add", "path": "members", "value": [{"value": "01J"}]},
                {"op": "REMOVE", "path": "members", "value": [{"value": "02J"}]}
            ]
        }))
        .unwrap();
        assert_eq!(p.operations.len(), 2);
        assert_eq!(p.operations[0].op, ScimPatchOperationType::Add);
        assert_eq!(p.operations[1].op, ScimPatchOperationType::Remove);
        assert_eq!(p.operations[0].path.as_deref(), Some("members"));
    }

    #[test]
    fn patch_rejects_unknown_verbs_and_unknown_fields() {
        assert!(
            serde_json::from_value::<ScimPatch>(serde_json::json!({
                "Operations": [{"op": "explode", "path": "members"}]
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<ScimPatch>(serde_json::json!({
                "Operations": [{"op": "add", "path": "members", "bogus": 1}]
            }))
            .is_err()
        );
    }
}
