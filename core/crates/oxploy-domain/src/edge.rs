//! Edge rules (P25.S01, EDG-001/EDG-002).
//!
//! A pure evaluator that matches a request against a project's rules and
//! decides allow, block, redirect, rewrite, challenge or log — the same
//! code the dry-run endpoint and the forward-auth hook run, so the two
//! always agree.
//!
//! The wire format and behaviour follow Temps' `temps-edge-rules`
//! (ADR-089), Copyright Temps Contributors, licensed MIT OR Apache-2.0;
//! the code here was written for Oxploy (see `NOTICE`). Country,
//! continent, ASN and hosting facts come from a GeoIP file the user
//! provides ([`GeoTable`]), never from a bundled database, because of
//! its licence.

#![warn(missing_docs)]

use std::collections::BTreeMap;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

/// Limits enforced on write ([`validate_rule`]).
pub mod limits {
    /// The most rules one project may hold.
    pub const RULES_PER_PROJECT: usize = 100;
    /// The most conditions one rule may test.
    pub const CONDITIONS_PER_RULE: usize = 32;
    /// The deepest expression tree nesting.
    pub const DEPTH: usize = 4;
    /// The most values in one `in` list.
    pub const LIST_VALUES: usize = 64;
    /// The most values in one `in_cidr` list.
    pub const CIDR_VALUES: usize = 1000;
    /// The most bytes one condition value may hold.
    pub const VALUE_BYTES: usize = 256;
    /// The most `*`/`?` wildcards one glob may hold.
    pub const GLOB_WILDCARDS: usize = 8;
    /// The longest rule name, in characters.
    pub const NAME_LENGTH: usize = 80;
    /// The most bytes a block body may hold.
    pub const BLOCK_BODY_BYTES: usize = 1024;
    /// The longest node id.
    pub const NODE_ID_LENGTH: usize = 64;
    /// The most regex conditions one rule may compile.
    pub const REGEX_CONDITIONS_PER_RULE: usize = 8;
}

/// A request attribute a condition tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    /// Client IP, resolved through trusted proxies.
    Ip,
    /// Two-letter ISO country code (GeoIP).
    Country,
    /// Continent code (GeoIP).
    Continent,
    /// Autonomous system number (GeoIP).
    Asn,
    /// Whether the client IP belongs to a hosting/cloud network (GeoIP).
    IsHostingProvider,
    /// Lowercase host without the port.
    Host,
    /// Normalized path without the query string.
    Path,
    /// Path exactly as received.
    RawPath,
    /// HTTP method.
    Method,
    /// A query parameter, named by `key`.
    Query,
    /// A request header, named by `key` (case-insensitive).
    Header,
    /// A cookie, named by `key`.
    Cookie,
    /// The `User-Agent` header.
    UserAgent,
    /// JA4 TLS fingerprint (HTTPS only).
    Ja4,
    /// Crawler / AI-agent classification.
    BotClass,
}

impl Field {
    /// Every field, for docs and tests.
    pub const ALL: [Field; 15] = [
        Self::Ip,
        Self::Country,
        Self::Continent,
        Self::Asn,
        Self::IsHostingProvider,
        Self::Host,
        Self::Path,
        Self::RawPath,
        Self::Method,
        Self::Query,
        Self::Header,
        Self::Cookie,
        Self::UserAgent,
        Self::Ja4,
        Self::BotClass,
    ];

    /// The plain-English label of the field.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ip => "Client IP",
            Self::Country => "Country",
            Self::Continent => "Continent",
            Self::Asn => "Network (ASN)",
            Self::IsHostingProvider => "Hosting provider network",
            Self::Host => "Host",
            Self::Path => "Path",
            Self::RawPath => "Raw path",
            Self::Method => "Method",
            Self::Query => "Query parameter",
            Self::Header => "Header",
            Self::Cookie => "Cookie",
            Self::UserAgent => "User agent",
            Self::Ja4 => "TLS fingerprint (JA4)",
            Self::BotClass => "Bot class",
        }
    }

    /// Whether the field tests a named item (`key` is required).
    #[must_use]
    pub const fn keyed(self) -> bool {
        matches!(self, Self::Query | Self::Header | Self::Cookie)
    }

    /// Whether the field needs the GeoIP table.
    #[must_use]
    pub const fn geo(self) -> bool {
        matches!(self, Self::Country | Self::Continent | Self::Asn | Self::IsHostingProvider)
    }

    /// Whether comparisons on the field always ignore case.
    #[must_use]
    pub const fn always_case_insensitive(self) -> bool {
        matches!(self, Self::Host | Self::Method | Self::Country | Self::Continent | Self::BotClass)
    }
}

/// How a condition compares the request value with its `values`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operator {
    /// Equal to the single value.
    Eq,
    /// Equal to any listed value.
    In,
    /// Client IP inside any listed CIDR.
    InCidr,
    /// Starts with the value.
    StartsWith,
    /// Ends with the value.
    EndsWith,
    /// Contains the value.
    Contains,
    /// `*` matches any run of characters (including `/`), `?` one character.
    Glob,
    /// Rust `regex` syntax: linear time, no look-around.
    Regex,
    /// The attribute is present (no value).
    Exists,
    /// The attribute is absent (no value).
    NotExists,
}

impl Operator {
    /// Operators whose `values` are a list.
    #[must_use]
    pub const fn is_list(self) -> bool {
        matches!(self, Self::In | Self::InCidr)
    }

    /// Operators that take no value.
    #[must_use]
    pub const fn is_presence(self) -> bool {
        matches!(self, Self::Exists | Self::NotExists)
    }

    /// The plain-English label of the operator.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Eq => "is",
            Self::In => "is any of",
            Self::InCidr => "is in",
            Self::StartsWith => "starts with",
            Self::EndsWith => "ends with",
            Self::Contains => "contains",
            Self::Glob => "matches pattern",
            Self::Regex => "matches regex",
            Self::Exists => "exists",
            Self::NotExists => "does not exist",
        }
    }
}

/// Which operators a field accepts: its typing rules on write.
#[must_use]
pub fn operators_for(field: Field) -> &'static [Operator] {
    const STRING_OPS: &[Operator] = &[
        Operator::StartsWith,
        Operator::Eq,
        Operator::In,
        Operator::EndsWith,
        Operator::Contains,
        Operator::Glob,
        Operator::Regex,
    ];
    const KEYED_OPS: &[Operator] = &[
        Operator::Exists,
        Operator::NotExists,
        Operator::Eq,
        Operator::In,
        Operator::Contains,
        Operator::Glob,
        Operator::Regex,
    ];
    match field {
        Field::Path | Field::UserAgent => STRING_OPS,
        Field::RawPath => &[Operator::Contains, Operator::Glob, Operator::Regex],
        Field::Host => &[Operator::Eq, Operator::In, Operator::EndsWith, Operator::Glob],
        Field::Method => &[Operator::Eq, Operator::In],
        Field::Ip => &[Operator::InCidr],
        Field::Country | Field::Continent | Field::Asn | Field::Ja4 | Field::BotClass => {
            &[Operator::Eq, Operator::In]
        }
        Field::IsHostingProvider => &[Operator::Eq],
        Field::Header => KEYED_OPS,
        Field::Query => &[
            Operator::Exists,
            Operator::NotExists,
            Operator::Eq,
            Operator::Contains,
            Operator::Glob,
            Operator::Regex,
        ],
        Field::Cookie => &[Operator::Exists, Operator::NotExists, Operator::Eq],
    }
}

/// How a group combines its children. `none` is `not(any(...))`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Combinator {
    /// Every child must match.
    All,
    /// Any child must match.
    Any,
    /// No child may match.
    None,
}

/// A single test against one request attribute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Condition {
    /// Node identifier, unique within the rule. Assigned by the server when
    /// empty; used to attach validation messages to the right condition.
    #[serde(default)]
    pub id: String,
    /// The attribute tested.
    pub field: Field,
    /// Header, query parameter or cookie name. Required for those fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// How the attribute is compared.
    pub op: Operator,
    /// One value for single-value operators, a list for `in`/`in_cidr`, none
    /// for `exists`/`not_exists`.
    #[serde(default)]
    pub values: Vec<String>,
    /// Compare without case. Always on for hosts, methods, countries and
    /// enumerated fields.
    #[serde(default)]
    pub case_insensitive: bool,
}

/// A group of conditions and nested groups.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    /// Node identifier, unique within the rule.
    #[serde(default)]
    pub id: String,
    /// How the children combine.
    pub combinator: Combinator,
    /// The child conditions and groups.
    #[serde(default)]
    pub children: Vec<Expression>,
}

/// A node of a rule's match expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Expression {
    /// A single test.
    Condition(Condition),
    /// A nested group.
    Group(Group),
}

impl Expression {
    /// The node identifier.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Expression::Condition(c) => &c.id,
            Expression::Group(g) => &g.id,
        }
    }
}

/// What a matching rule does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// Return an error response. Status 400–599.
    Block {
        /// The HTTP status answered.
        status: u16,
        /// Plain-text body, up to 1024 bytes. Empty for a short default.
        #[serde(default)]
        body: String,
    },
    /// Skip the remaining edge rules. Signature checks, attack mode and
    /// the access gate still apply (they run around the rules).
    Allow,
    /// Serve the proof-of-work challenge unless the visitor holds
    /// clearance (P25.S02).
    Challenge,
    /// Redirect to a path or an absolute URL. `{path}` and `{query}`
    /// insert the visitor's normalized path and raw query string.
    Redirect {
        /// Where the visitor goes.
        target: String,
        /// 301, 302, 303, 307 or 308.
        status: u16,
    },
    /// Rewrite the request: onto `target_path` when set, and with the
    /// named headers set on it. The proxies hand the rewrite to the app
    /// through the answer headers of the forward-auth hook (see the API
    /// router); the path part travels as `X-Oxploy-Rewrite-Path`.
    Rewrite {
        /// The path the app should see, when it changes.
        #[serde(default)]
        target_path: Option<String>,
        /// Headers to set on the request, by name.
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
    /// Record the match and keep evaluating.
    Log,
}

impl Action {
    /// The action without its parameters.
    #[must_use]
    pub const fn kind(&self) -> ActionKind {
        match self {
            Self::Block { .. } => ActionKind::Block,
            Self::Allow => ActionKind::Allow,
            Self::Challenge => ActionKind::Challenge,
            Self::Redirect { .. } => ActionKind::Redirect,
            Self::Rewrite { .. } => ActionKind::Rewrite,
            Self::Log => ActionKind::Log,
        }
    }
}

/// The action type without its parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    /// Block the request.
    Block,
    /// Allow the request and stop evaluating rules.
    Allow,
    /// Challenge the visitor with proof of work.
    Challenge,
    /// Redirect the visitor.
    Redirect,
    /// Rewrite the request.
    Rewrite,
    /// Record the match and keep evaluating.
    Log,
}

impl ActionKind {
    /// The lowercase wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Allow => "allow",
            Self::Challenge => "challenge",
            Self::Redirect => "redirect",
            Self::Rewrite => "rewrite",
            Self::Log => "log",
        }
    }
}

/// `log_only` evaluates the rule and records matches but never acts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// A match acts.
    Enforce,
    /// A match is only recorded.
    LogOnly,
}

impl Mode {
    /// The lowercase wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Enforce => "enforce",
            Self::LogOnly => "log_only",
        }
    }

    /// Parse a wire name.
    #[must_use]
    pub fn parse(value: &str) -> Option<Mode> {
        match value {
            "enforce" => Some(Self::Enforce),
            "log_only" => Some(Self::LogOnly),
            _ => None,
        }
    }
}

/// A rule as the engine sees it: everything needed to compile and evaluate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleDefinition {
    /// The rule's id (a ULID in storage).
    pub id: String,
    /// The human name.
    pub name: String,
    /// Whether the rule runs at all.
    pub enabled: bool,
    /// Enforce or log-only.
    pub mode: Mode,
    /// `None` applies the rule to every environment of the project.
    pub environment_id: Option<String>,
    /// The match expression (its root group).
    pub expression: Group,
    /// What a match does.
    pub action: Action,
}

/// One way a rule is wrong, attached to the node it belongs to (the empty
/// string for the rule as a whole).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleIssue {
    /// The offending node id, or empty for the whole rule.
    pub node_id: String,
    /// What is wrong, as one sentence.
    pub message: String,
}

impl RuleIssue {
    fn all(message: impl Into<String>) -> Self {
        RuleIssue { node_id: String::new(), message: message.into() }
    }
    fn at(node_id: &str, message: impl Into<String>) -> Self {
        RuleIssue { node_id: node_id.to_owned(), message: message.into() }
    }
}

/// Assign an id to every node that has none (`n1`, `n2`, … in tree order),
/// so validation messages and compiled programs can name them.
pub fn assign_ids(group: &mut Group) {
    fn walk(expr: &mut Expression, next: &mut u32) {
        *next += 1;
        let id = format!("n{next}");
        match expr {
            Expression::Condition(c) => {
                if c.id.is_empty() {
                    c.id = id;
                }
            }
            Expression::Group(g) => {
                if g.id.is_empty() {
                    g.id = id;
                }
                for child in &mut g.children {
                    walk(child, next);
                }
            }
        }
    }
    if group.id.is_empty() {
        group.id.push_str("root");
    }
    let mut next = 0u32;
    for child in &mut group.children {
        walk(child, &mut next);
    }
}

fn count_conditions(expr: &Expression) -> usize {
    match expr {
        Expression::Condition(_) => 1,
        Expression::Group(g) => g.children.iter().map(count_conditions).sum(),
    }
}

fn valid_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

const METHODS: &[&str] = &["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];
const CONTINENTS: &[&str] = &["AF", "AN", "AS", "EU", "NA", "OC", "SA"];
const BOT_CLASSES: &[&str] = &["human", "search_engine", "ai_crawler", "ai_agent", "unknown_bot"];

fn validate_condition(c: &Condition, issues: &mut Vec<RuleIssue>) {
    let at = |issues: &mut Vec<RuleIssue>, msg: String| issues.push(RuleIssue::at(&c.id, msg));
    if c.id.chars().count() > limits::NODE_ID_LENGTH {
        at(
            issues,
            format!("node id '{}' is longer than {} characters", c.id, limits::NODE_ID_LENGTH),
        );
    }
    if !operators_for(c.field).contains(&c.op) {
        at(issues, format!("{} does not accept '{}'", c.field.label(), c.op.label()));
    }
    if c.field.keyed() {
        match c.key.as_deref().map(str::trim) {
            Some(k) if !k.is_empty() => {}
            _ => at(
                issues,
                format!(
                    "a {} needs a key (which {} to test)",
                    c.field.label(),
                    c.field.label().to_lowercase()
                ),
            ),
        }
    } else if c.key.as_ref().is_some_and(|k| !k.trim().is_empty()) {
        at(issues, format!("{} takes no key", c.field.label()));
    }
    if let Some(k) = &c.key {
        if k.len() > limits::VALUE_BYTES {
            at(issues, "the key is too long".to_owned());
        }
        if c.field == Field::Header && !k.trim().is_empty() && !valid_header_name(k.trim()) {
            at(issues, format!("'{k}' is not a header name"));
        }
    }
    if c.op.is_presence() {
        if !c.values.is_empty() {
            at(issues, format!("'{}' takes no values", c.op.label()));
        }
        return;
    }
    if c.values.is_empty() {
        at(issues, format!("'{}' needs at least one value", c.op.label()));
        return;
    }
    let cap = if c.op == Operator::InCidr { limits::CIDR_VALUES } else { limits::LIST_VALUES };
    if c.op.is_list() && c.values.len() > cap {
        at(issues, format!("at most {cap} values are allowed"));
    }
    if !c.op.is_list() && c.values.len() > 1 {
        at(issues, format!("'{}' takes exactly one value", c.op.label()));
    }
    for v in &c.values {
        if v.len() > limits::VALUE_BYTES {
            at(issues, format!("value '{:.32}…' is longer than {} bytes", v, limits::VALUE_BYTES));
        }
        match c.op {
            Operator::InCidr => {
                if parse_cidr(v).is_none() {
                    at(issues, format!("'{v}' is not a CIDR range such as 203.0.113.0/24"));
                }
            }
            Operator::Glob => {
                let wild = v.bytes().filter(|b| *b == b'*' || *b == b'?').count();
                if wild > limits::GLOB_WILDCARDS {
                    at(
                        issues,
                        format!("glob '{v}' has more than {} wildcards", limits::GLOB_WILDCARDS),
                    );
                }
            }
            Operator::Regex
                if regex_pattern(v, c.case_insensitive || c.field.always_case_insensitive())
                    .is_err() =>
            {
                at(issues, format!("'{v}' is not a valid regex"))
            }
            _ => {}
        }
        match c.field {
            Field::Method if !METHODS.contains(&v.to_ascii_uppercase().as_str()) => {
                at(issues, format!("'{v}' is not an HTTP method"));
            }
            Field::Country if !(v.len() == 2 && v.bytes().all(|b| b.is_ascii_alphabetic())) => {
                at(issues, format!("'{v}' is not a two-letter country code"));
            }
            Field::Continent if !CONTINENTS.contains(&v.to_ascii_uppercase().as_str()) => {
                at(issues, format!("'{v}' is not a continent code (AF, AN, AS, EU, NA, OC, SA)"));
            }
            Field::Asn if v.parse::<u32>().is_err() => {
                at(issues, format!("'{v}' is not an AS number"));
            }
            Field::IsHostingProvider
                if !matches!(v.to_ascii_lowercase().as_str(), "true" | "false") =>
            {
                at(issues, format!("'{v}' is not true or false"));
            }
            Field::BotClass if !BOT_CLASSES.contains(&v.to_ascii_lowercase().as_str()) => {
                at(issues, format!("'{v}' is not a bot class ({})", BOT_CLASSES.join(", ")));
            }
            _ => {}
        }
    }
}

fn validate_group(g: &Group, depth: usize, issues: &mut Vec<RuleIssue>) {
    if depth > limits::DEPTH {
        issues.push(RuleIssue::at(&g.id, format!("groups nest at most {} deep", limits::DEPTH)));
        return;
    }
    if g.id.chars().count() > limits::NODE_ID_LENGTH {
        issues.push(RuleIssue::at(&g.id, "the node id is too long".to_owned()));
    }
    for child in &g.children {
        match child {
            Expression::Condition(c) => validate_condition(c, issues),
            Expression::Group(inner) => validate_group(inner, depth + 1, issues),
        }
    }
}

/// Validate a rule on write. An empty result means the rule is good; the
/// API turns a non-empty one into a `422`.
#[must_use]
pub fn validate_rule(name: &str, expression: &Group, action: &Action) -> Vec<RuleIssue> {
    let mut issues = Vec::new();
    let name = name.trim();
    if name.is_empty() {
        issues.push(RuleIssue::all("the rule needs a name"));
    } else if name.chars().count() > limits::NAME_LENGTH {
        issues.push(RuleIssue::all(format!(
            "the name is longer than {} characters",
            limits::NAME_LENGTH
        )));
    }
    let conditions = expression.children.iter().map(count_conditions).sum::<usize>();
    if conditions == 0 {
        issues.push(RuleIssue::all("the rule tests nothing: add at least one condition"));
    } else if conditions > limits::CONDITIONS_PER_RULE {
        issues.push(RuleIssue::all(format!(
            "at most {} conditions are allowed",
            limits::CONDITIONS_PER_RULE
        )));
    }
    validate_group(expression, 1, &mut issues);
    match action {
        Action::Block { status, body } => {
            if !(400..=599).contains(status) {
                issues
                    .push(RuleIssue::all(format!("a block status must be 400–599, not {status}")));
            }
            if body.len() > limits::BLOCK_BODY_BYTES {
                issues.push(RuleIssue::all(format!(
                    "the block body is longer than {} bytes",
                    limits::BLOCK_BODY_BYTES
                )));
            }
        }
        Action::Redirect { target, status } => {
            if !matches!(status, 301 | 302 | 303 | 307 | 308) {
                issues.push(RuleIssue::all(format!(
                    "a redirect status must be 301, 302, 303, 307 or 308, not {status}"
                )));
            }
            let t = target.trim();
            if t.is_empty() || t.len() > 1024 {
                issues.push(RuleIssue::all("the redirect target is empty or too long"));
            } else if !(t.starts_with('/') || t.starts_with("http://") || t.starts_with("https://"))
            {
                issues.push(RuleIssue::all("the redirect target must be a path or an http(s) URL"));
            }
        }
        Action::Rewrite { target_path, headers } => {
            if let Some(p) = target_path
                && (!p.starts_with('/') || p.len() > 1024)
            {
                issues.push(RuleIssue::all(
                    "the rewrite path must start with / and be at most 1024 characters",
                ));
            }
            if target_path.is_none() && headers.is_empty() {
                issues.push(RuleIssue::all("a rewrite needs a new path or at least one header"));
            }
            for (name, value) in headers {
                if !valid_header_name(name) {
                    issues.push(RuleIssue::all(format!("'{name}' is not a header name")));
                }
                if value.len() > limits::VALUE_BYTES {
                    issues
                        .push(RuleIssue::all(format!("the value of header '{name}' is too long")));
                }
            }
        }
        Action::Allow | Action::Challenge | Action::Log => {}
    }
    issues
}

/// Parse one CIDR (`203.0.113.0/24`, `2001:db8::/32`, or a bare address as
/// a /32 or /128). `None` when it is not one.
#[must_use]
pub fn parse_cidr(text: &str) -> Option<(IpAddr, u8)> {
    let (addr, prefix) = match text.trim().split_once('/') {
        Some((a, p)) => (a, p.parse::<u8>().ok()?),
        None => (text.trim(), u8::MAX),
    };
    let ip: IpAddr = addr.parse().ok()?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    let prefix = if prefix == u8::MAX { max } else { prefix };
    (prefix <= max).then_some((ip, prefix))
}

fn ip_in_cidr(ip: IpAddr, network: IpAddr, prefix: u8) -> bool {
    match (ip, network) {
        (IpAddr::V4(a), IpAddr::V4(n)) => {
            let a = u32::from(a);
            let n = u32::from(n);
            let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
            a & mask == n & mask
        }
        (IpAddr::V6(a), IpAddr::V6(n)) => {
            let a = u128::from(a);
            let n = u128::from(n);
            let mask = if prefix == 0 { 0 } else { u128::MAX << (128 - prefix) };
            a & mask == n & mask
        }
        _ => false,
    }
}

/// Whether `ip` is inside the CIDR `cidr`.
#[must_use]
pub fn ip_in_cidr_str(ip: IpAddr, cidr: &str) -> bool {
    parse_cidr(cidr).is_some_and(|(net, prefix)| ip_in_cidr(ip, net, prefix))
}

fn glob_to_regex(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len() + 2);
    out.push('^');
    for ch in pattern.chars() {
        match ch {
            '*' => out.push_str(".*"),
            '?' => out.push('.'),
            c => out.push_str(&regex::escape(&c.to_string())),
        }
    }
    out.push('$');
    out
}

fn regex_pattern(value: &str, case_insensitive: bool) -> Result<String, regex::Error> {
    let pattern = if case_insensitive && !value.starts_with("(?i)") {
        format!("(?i){value}")
    } else {
        value.to_owned()
    };
    regex::Regex::new(&pattern).map(|_| pattern)
}

/// GeoIP facts about the client, from the user's own GeoIP file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GeoFacts {
    /// Two-letter country code, uppercase.
    pub country: Option<String>,
    /// Continent code (AF, AN, AS, EU, NA, OC, SA).
    pub continent: Option<String>,
    /// Autonomous system number, as text.
    pub asn: Option<String>,
    /// Whether the network is a hosting provider's.
    pub hosting: bool,
}

/// A GeoIP table parsed from a CSV file the user provides.
///
/// One row per CIDR, `cidr,country,continent,asn,hosting` (`hosting` is
/// `true`/`1`).
/// `#` lines and a header row are skipped; a bad row is skipped, with the
/// count reported by [`GeoTable::skipped`].
#[derive(Debug, Clone, Default)]
pub struct GeoTable {
    rows: Vec<(IpAddr, u8, GeoFacts)>,
    skipped: usize,
}

impl GeoTable {
    /// Parse the CSV text of a GeoIP file.
    #[must_use]
    pub fn parse_csv(text: &str) -> GeoTable {
        let mut table = GeoTable::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let cells: Vec<&str> = line.split(',').map(str::trim).collect();
            let Some((net, prefix)) = cells.first().and_then(|c| parse_cidr(c)) else {
                // A header row lands here too; count anything else as bad.
                if !line.to_ascii_lowercase().starts_with("cidr") {
                    table.skipped += 1;
                }
                continue;
            };
            let cell = |i: usize| cells.get(i).copied().filter(|s| !s.is_empty());
            let facts = GeoFacts {
                country: cell(1).map(|s| s.to_ascii_uppercase()),
                continent: cell(2).map(|s| s.to_ascii_uppercase()),
                asn: cell(3).map(ToOwned::to_owned),
                hosting: cell(4).is_some_and(|s| {
                    matches!(s.to_ascii_lowercase().as_str(), "true" | "1" | "yes")
                }),
            };
            table.rows.push((net, prefix, facts));
        }
        // Longest prefix first, so a specific row wins over a broad one.
        table.rows.sort_by_key(|(_, prefix, _)| std::cmp::Reverse(*prefix));
        table
    }

    /// How many non-header rows could not be read.
    #[must_use]
    pub const fn skipped(&self) -> usize {
        self.skipped
    }

    /// How many rows the table holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether the table holds no row.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The facts for `ip`, or defaults when no row covers it.
    #[must_use]
    pub fn lookup(&self, ip: IpAddr) -> GeoFacts {
        self.rows
            .iter()
            .find(|(net, prefix, _)| ip_in_cidr(ip, *net, *prefix))
            .map_or_else(GeoFacts::default, |(_, _, facts)| facts.clone())
    }
}

/// The request a rule tests, as the proxy's forward-auth hook reports it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RequestView {
    /// Host without the port, lowercase.
    pub host: String,
    /// Normalized path (percent-decoded, dot segments resolved, duplicate
    /// slashes collapsed, no query string).
    pub path: String,
    /// Path exactly as received, without the query string.
    pub raw_path: String,
    /// HTTP method, uppercase.
    pub method: String,
    /// Query parameters, in order.
    pub query: Vec<(String, String)>,
    /// Raw query string, without `?`.
    pub raw_query: String,
    /// Headers by lowercase name.
    pub headers: BTreeMap<String, String>,
    /// Cookies by name.
    pub cookies: BTreeMap<String, String>,
    /// The client IP, when known.
    pub client_ip: Option<IpAddr>,
    /// GeoIP facts for the client.
    pub geo: GeoFacts,
    /// JA4 TLS fingerprint, when the proxy computed one.
    pub ja4: Option<String>,
    /// Bot classification, when the proxy computed one.
    pub bot_class: Option<String>,
}

impl RequestView {
    /// Build a view from parts, normalizing the path and parsing the
    /// query string from `raw_uri` when `query` is empty. Header names are
    /// lowercased here.
    #[must_use]
    pub fn from_parts(
        host: &str,
        raw_uri: &str,
        method: &str,
        query: Vec<(String, String)>,
        headers: BTreeMap<String, String>,
        cookies: BTreeMap<String, String>,
        client_ip: Option<IpAddr>,
    ) -> RequestView {
        let (raw_path, raw_query) = match raw_uri.split_once('?') {
            Some((p, q)) => (p.to_owned(), q.to_owned()),
            None => (raw_uri.to_owned(), String::new()),
        };
        let query =
            if query.is_empty() && !raw_query.is_empty() { parse_query(&raw_query) } else { query };
        RequestView {
            host: host.trim().to_ascii_lowercase(),
            path: normalize_path(&raw_path),
            raw_path,
            method: method.trim().to_ascii_uppercase(),
            query,
            raw_query,
            headers: headers.into_iter().map(|(k, v)| (k.to_ascii_lowercase(), v)).collect(),
            cookies,
            client_ip,
            geo: GeoFacts::default(),
            ja4: None,
            bot_class: None,
        }
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(&name.to_ascii_lowercase()).map(String::as_str)
    }

    fn field_value(&self, c: &Condition) -> Option<String> {
        match c.field {
            Field::Ip => self.client_ip.map(|ip| ip.to_string()),
            Field::Country => self.geo.country.clone(),
            Field::Continent => self.geo.continent.clone(),
            Field::Asn => self.geo.asn.clone(),
            Field::IsHostingProvider => Some(self.geo.hosting.to_string()),
            Field::Host => Some(self.host.clone()),
            Field::Path => Some(self.path.clone()),
            Field::RawPath => Some(self.raw_path.clone()),
            Field::Method => Some(self.method.clone()),
            Field::Query => {
                let key = c.key.as_deref()?;
                self.query.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
            }
            Field::Header => {
                let key = c.key.as_deref()?;
                self.header(key).map(ToOwned::to_owned)
            }
            Field::Cookie => {
                let key = c.key.as_deref()?;
                self.cookies.get(key).cloned()
            }
            Field::UserAgent => self.header("user-agent").map(ToOwned::to_owned),
            Field::Ja4 => self.ja4.clone(),
            Field::BotClass => self.bot_class.clone(),
        }
    }
}

/// Parse a query string into pairs (repeated keys kept, `+` is a space).
#[must_use]
pub fn parse_query(raw: &str) -> Vec<(String, String)> {
    raw.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((k, v)) => (percent_decode(k, true), percent_decode(v, true)),
            None => (percent_decode(pair, true), String::new()),
        })
        .collect()
}

/// Parse a `Cookie` header value into pairs.
#[must_use]
pub fn parse_cookies(header: &str) -> BTreeMap<String, String> {
    header
        .split(';')
        .filter_map(|pair| {
            let (k, v) = pair.trim().split_once('=')?;
            Some((k.trim().to_owned(), v.trim().trim_matches('"').to_owned()))
        })
        .collect()
}

fn percent_decode(text: &str, plus_as_space: bool) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                if let Ok(byte) = u8::from_str_radix(hex, 16) {
                    out.push(byte);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Normalize a path: percent-decode, collapse duplicate slashes, resolve
/// `.`/`..` segments (never above the root), keep a trailing slash.
#[must_use]
pub fn normalize_path(raw: &str) -> String {
    let decoded = percent_decode(raw, false);
    let trailing = decoded.len() > 1 && decoded.ends_with('/');
    let mut segments: Vec<&str> = Vec::new();
    for seg in decoded.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            s => segments.push(s),
        }
    }
    let mut out = String::from("/");
    out.push_str(&segments.join("/"));
    if trailing && !out.ends_with('/') {
        out.push('/');
    }
    out
}

/// What evaluation decided.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    /// Let the request through (no rule acted, or an allow rule matched).
    Allow,
    /// Answer with this status and body.
    Block {
        /// HTTP status.
        status: u16,
        /// Plain-text body.
        body: String,
    },
    /// Send the visitor elsewhere.
    Redirect {
        /// Rendered target (`{path}`/`{query}` substituted).
        target: String,
        /// HTTP status.
        status: u16,
    },
    /// Rewrite before it reaches the app.
    Rewrite {
        /// The new path, when it changes.
        target_path: Option<String>,
        /// Headers to set.
        headers: BTreeMap<String, String>,
    },
    /// Ask for the proof-of-work challenge.
    Challenge,
}

/// One rule's part in an evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleTrace {
    /// The rule's id.
    pub rule_id: String,
    /// Whether its expression matched.
    pub matched: bool,
    /// Whether the rule enforces (false in `log_only` mode).
    pub enforced: bool,
    /// The action it would take on a match.
    pub action: ActionKind,
}

/// The outcome of evaluating every rule against one request.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Evaluation {
    /// The decision.
    pub decision: Decision,
    /// The rule that decided, when one did.
    pub matched_rule_id: Option<String>,
    /// Per-rule trace, in evaluation order.
    pub trace: Vec<RuleTrace>,
    /// Ids of rules that matched but did not act (log-only mode, or a
    /// `log` action): the caller records these.
    pub logged_rule_ids: Vec<String>,
}

/// A rule compiled for evaluation: regexes and globs are built once.
#[derive(Debug, Clone)]
pub struct Program {
    rule: RuleDefinition,
    root: CompiledGroup,
}

#[derive(Debug, Clone)]
struct CompiledGroup {
    combinator: Combinator,
    children: Vec<CompiledExpression>,
}

#[derive(Debug, Clone)]
enum CompiledExpression {
    Condition(CompiledCondition),
    Group(CompiledGroup),
}

#[derive(Debug, Clone)]
struct CompiledCondition {
    condition: Condition,
    regex: Option<regex::Regex>,
    cidrs: Vec<(IpAddr, u8)>,
}

impl Program {
    /// Compile a rule. Fails with the validation issues when the rule is
    /// invalid (the same issues [`validate_rule`] reports).
    ///
    /// # Errors
    ///
    /// The validation issues of the rule.
    pub fn compile(rule: RuleDefinition) -> Result<Program, Vec<RuleIssue>> {
        let issues = validate_rule(&rule.name, &rule.expression, &rule.action);
        if !issues.is_empty() {
            return Err(issues);
        }
        Ok(Program { root: compile_group(&rule.expression), rule })
    }

    /// The rule this program runs.
    #[must_use]
    pub fn rule(&self) -> &RuleDefinition {
        &self.rule
    }

    /// Whether the program applies to `environment_id` (`None` in the
    /// rule means every environment; a request with no environment only
    /// matches rules that apply to all).
    #[must_use]
    pub fn applies_to(&self, environment_id: Option<&str>) -> bool {
        match &self.rule.environment_id {
            None => true,
            Some(env) => environment_id == Some(env.as_str()),
        }
    }
}

fn compile_condition(c: &Condition) -> CompiledCondition {
    let case_insensitive = c.case_insensitive || c.field.always_case_insensitive();
    let regex = match c.op {
        Operator::Regex => c.values.first().and_then(|v| {
            regex_pattern(v, case_insensitive).ok().and_then(|p| regex::Regex::new(&p).ok())
        }),
        Operator::Glob => c.values.first().and_then(|v| {
            let p = glob_to_regex(v);
            let p = if case_insensitive { format!("(?i){p}") } else { p };
            regex::Regex::new(&p).ok()
        }),
        _ => None,
    };
    let cidrs = if c.op == Operator::InCidr {
        c.values.iter().filter_map(|v| parse_cidr(v)).collect()
    } else {
        Vec::new()
    };
    CompiledCondition { condition: c.clone(), regex, cidrs }
}

fn compile_group(g: &Group) -> CompiledGroup {
    CompiledGroup {
        combinator: g.combinator,
        children: g
            .children
            .iter()
            .map(|e| match e {
                Expression::Condition(c) => CompiledExpression::Condition(compile_condition(c)),
                Expression::Group(inner) => CompiledExpression::Group(compile_group(inner)),
            })
            .collect(),
    }
}

fn fold(c: &Condition, value: &str, case_insensitive: bool) -> String {
    if case_insensitive || c.field.always_case_insensitive() {
        value.to_ascii_lowercase()
    } else {
        value.to_owned()
    }
}

fn test_condition(compiled: &CompiledCondition, req: &RequestView) -> bool {
    let c = &compiled.condition;
    let present = req.field_value(c);
    match c.op {
        Operator::Exists => present.is_some(),
        Operator::NotExists => present.is_none(),
        Operator::InCidr => match req.client_ip {
            Some(ip) => compiled.cidrs.iter().any(|(net, prefix)| ip_in_cidr(ip, *net, *prefix)),
            None => false,
        },
        Operator::Regex | Operator::Glob => match (present.as_deref(), &compiled.regex) {
            (Some(v), Some(re)) => re.is_match(v),
            _ => false,
        },
        _ => {
            let Some(value) = present else { return false };
            let ci = c.case_insensitive || c.field.always_case_insensitive();
            let value = fold(c, &value, ci);
            let wanted: Vec<String> = c.values.iter().map(|v| fold(c, v, ci)).collect();
            match c.op {
                Operator::Eq => wanted.iter().any(|w| &value == w),
                Operator::In => wanted.contains(&value),
                Operator::StartsWith => wanted.iter().any(|w| value.starts_with(w.as_str())),
                Operator::EndsWith => wanted.iter().any(|w| value.ends_with(w.as_str())),
                Operator::Contains => wanted.iter().any(|w| value.contains(w.as_str())),
                Operator::InCidr
                | Operator::Regex
                | Operator::Glob
                | Operator::Exists
                | Operator::NotExists => false,
            }
        }
    }
}

fn test_group(group: &CompiledGroup, req: &RequestView) -> bool {
    match group.combinator {
        Combinator::All => group.children.iter().all(|e| test_node(e, req)),
        Combinator::Any => group.children.iter().any(|e| test_node(e, req)),
        Combinator::None => !group.children.iter().any(|e| test_node(e, req)),
    }
}

fn test_node(node: &CompiledExpression, req: &RequestView) -> bool {
    match node {
        CompiledExpression::Condition(c) => test_condition(c, req),
        CompiledExpression::Group(g) => test_group(g, req),
    }
}

fn render_redirect(template: &str, req: &RequestView) -> String {
    template.replace("{path}", &req.path).replace("{query}", &req.raw_query)
}

/// Evaluate the enabled programs (in order) against one request. The
/// dry-run endpoint and the forward-auth hook both call this, so their
/// decisions cannot drift.
///
/// A matching `enforce` rule acts and stops evaluation, except `log`,
/// which is recorded and evaluation continues. A matching `log_only` rule
/// is recorded and never acts. No acting match means allow.
#[must_use]
pub fn evaluate(programs: &[Program], req: &RequestView) -> Evaluation {
    let mut trace = Vec::new();
    let mut logged = Vec::new();
    for program in programs {
        let rule = &program.rule;
        if !rule.enabled {
            continue;
        }
        let matched = test_group(&program.root, req);
        let enforced = rule.mode == Mode::Enforce;
        trace.push(RuleTrace {
            rule_id: rule.id.clone(),
            matched,
            enforced,
            action: rule.action.kind(),
        });
        if !matched {
            continue;
        }
        if !enforced {
            logged.push(rule.id.clone());
            continue;
        }
        match &rule.action {
            Action::Log => {
                logged.push(rule.id.clone());
            }
            Action::Allow => {
                return Evaluation {
                    decision: Decision::Allow,
                    matched_rule_id: Some(rule.id.clone()),
                    trace,
                    logged_rule_ids: logged,
                };
            }
            Action::Block { status, body } => {
                return Evaluation {
                    decision: Decision::Block {
                        status: *status,
                        body: if body.is_empty() {
                            "Blocked by an edge rule.".to_owned()
                        } else {
                            body.clone()
                        },
                    },
                    matched_rule_id: Some(rule.id.clone()),
                    trace,
                    logged_rule_ids: logged,
                };
            }
            Action::Challenge => {
                return Evaluation {
                    decision: Decision::Challenge,
                    matched_rule_id: Some(rule.id.clone()),
                    trace,
                    logged_rule_ids: logged,
                };
            }
            Action::Redirect { target, status } => {
                return Evaluation {
                    decision: Decision::Redirect {
                        target: render_redirect(target, req),
                        status: *status,
                    },
                    matched_rule_id: Some(rule.id.clone()),
                    trace,
                    logged_rule_ids: logged,
                };
            }
            Action::Rewrite { target_path, headers } => {
                return Evaluation {
                    decision: Decision::Rewrite {
                        target_path: target_path.clone(),
                        headers: headers.clone(),
                    },
                    matched_rule_id: Some(rule.id.clone()),
                    trace,
                    logged_rule_ids: logged,
                };
            }
        }
    }
    Evaluation { decision: Decision::Allow, matched_rule_id: None, trace, logged_rule_ids: logged }
}

/// Compile and evaluate `rules` in one call (the dry run of a stored set).
/// Rules that do not compile are skipped; their issues belong to the
/// write that stored them.
#[must_use]
pub fn evaluate_rules(rules: &[RuleDefinition], req: &RequestView) -> Evaluation {
    let programs: Vec<Program> =
        rules.iter().filter_map(|r| Program::compile(r.clone()).ok()).collect();
    evaluate(&programs, req)
}

fn describe_condition(c: &Condition) -> String {
    let keyed = match (c.field.keyed(), c.key.as_deref()) {
        (true, Some(k)) => format!("{} {} ", c.field.label().to_lowercase(), k),
        _ => format!("{} ", c.field.label().to_lowercase()),
    };
    if c.op.is_presence() {
        return format!("{keyed}{}", c.op.label());
    }
    let values: Vec<String> = c.values.iter().map(|v| format!("'{v}'")).collect();
    let joined = if c.op.is_list() {
        format!("any of {}", values.join(", "))
    } else {
        values.first().cloned().unwrap_or_default()
    };
    format!("{keyed}{} {joined}", c.op.label())
}

fn describe_group(group: &Group) -> String {
    let parts: Vec<String> = group
        .children
        .iter()
        .map(|e| match e {
            Expression::Condition(c) => describe_condition(c),
            Expression::Group(g) => format!("({})", describe_group(g)),
        })
        .collect();
    match group.combinator {
        Combinator::All => parts.join(" and "),
        Combinator::Any => parts.join(" or "),
        Combinator::None => format!("none of: {}", parts.join("; ")),
    }
}

/// The plain-English sentence for a rule: when it matches, what it does.
#[must_use]
pub fn describe_rule(rule: &RuleDefinition) -> String {
    let when = describe_group(&rule.expression);
    let what = match &rule.action {
        Action::Block { status, .. } => format!("block the request with {status}"),
        Action::Allow => "allow the request and skip the remaining rules".to_owned(),
        Action::Challenge => "show the proof-of-work challenge".to_owned(),
        Action::Redirect { target, status } => format!("redirect to {target} with {status}"),
        Action::Rewrite { target_path, headers } => {
            let mut parts: Vec<String> = Vec::new();
            if let Some(p) = target_path {
                parts.push(format!("rewrite the path to '{p}'"));
            }
            if !headers.is_empty() {
                parts.push(format!(
                    "set header(s) {}",
                    headers.keys().cloned().collect::<Vec<_>>().join(", ")
                ));
            }
            parts.join(" and ")
        }
        Action::Log => "log the match and keep evaluating".to_owned(),
    };
    let mode = if rule.mode == Mode::LogOnly { " (log only: never acts)" } else { "" };
    format!("When {when}: {what}{mode}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req() -> RequestView {
        let mut headers = BTreeMap::new();
        headers.insert("User-Agent".to_owned(), "Mozilla/5.0".to_owned());
        headers.insert("X-Flag".to_owned(), "on".to_owned());
        let mut cookies = BTreeMap::new();
        cookies.insert("session".to_owned(), "abc".to_owned());
        let mut view = RequestView::from_parts(
            "App.Example.com:443",
            "/admin/panel?debug=1&debug=2",
            "get",
            Vec::new(),
            headers,
            cookies,
            Some("203.0.113.9".parse().expect("ip")),
        );
        view.geo = GeoFacts {
            country: Some("NL".to_owned()),
            continent: Some("EU".to_owned()),
            asn: Some("64500".to_owned()),
            hosting: true,
        };
        view
    }

    fn rule(name: &str, group: Group, action: Action) -> RuleDefinition {
        RuleDefinition {
            id: name.to_owned(),
            name: name.to_owned(),
            enabled: true,
            mode: Mode::Enforce,
            environment_id: None,
            expression: group,
            action,
        }
    }

    fn cond(field: Field, op: Operator, values: &[&str]) -> Expression {
        Expression::Condition(Condition {
            id: String::new(),
            field,
            key: None,
            op,
            values: values.iter().map(|v| (*v).to_owned()).collect(),
            case_insensitive: false,
        })
    }

    fn all(children: Vec<Expression>) -> Group {
        Group { id: "root".to_owned(), combinator: Combinator::All, children }
    }

    #[test]
    fn path_and_host_block() {
        let r = rule(
            "admin",
            all(vec![cond(Field::Path, Operator::StartsWith, &["/admin"])]),
            Action::Block { status: 403, body: String::new() },
        );
        let ev = evaluate_rules(std::slice::from_ref(&r), &req());
        assert_eq!(
            ev.decision,
            Decision::Block { status: 403, body: "Blocked by an edge rule.".to_owned() }
        );
        assert_eq!(ev.matched_rule_id.as_deref(), Some("admin"));
        // Live and dry run are the same function; compile once, same answer.
        let program = Program::compile(r).expect("compiles");
        assert_eq!(evaluate(&[program], &req()).decision, ev.decision);
    }

    #[test]
    fn cidr_and_country() {
        let ip_rule = rule(
            "ip",
            all(vec![cond(Field::Ip, Operator::InCidr, &["203.0.113.0/24", "198.51.100.0/24"])]),
            Action::Block { status: 403, body: String::new() },
        );
        assert!(matches!(
            evaluate_rules(std::slice::from_ref(&ip_rule), &req()).decision,
            Decision::Block { .. }
        ));
        let country_rule = rule(
            "country",
            all(vec![cond(Field::Country, Operator::In, &["de", "NL"])]),
            Action::Block { status: 451, body: String::new() },
        );
        assert!(matches!(
            evaluate_rules(std::slice::from_ref(&country_rule), &req()).decision,
            Decision::Block { status: 451, .. }
        ));
        let hosting = rule(
            "hosting",
            all(vec![cond(Field::IsHostingProvider, Operator::Eq, &["true"])]),
            Action::Log,
        );
        let ev = evaluate_rules(std::slice::from_ref(&hosting), &req());
        assert_eq!(ev.decision, Decision::Allow);
        assert_eq!(ev.logged_rule_ids, vec!["hosting".to_owned()]);
    }

    #[test]
    fn combinators_and_keyed_fields() {
        let view = req();
        let none_rule = rule(
            "none",
            Group {
                id: "root".to_owned(),
                combinator: Combinator::None,
                children: vec![
                    cond(Field::Path, Operator::StartsWith, &["/public"]),
                    cond(Field::Path, Operator::StartsWith, &["/admin"]),
                ],
            },
            Action::Block { status: 403, body: String::new() },
        );
        assert_eq!(
            evaluate_rules(std::slice::from_ref(&none_rule), &view).decision,
            Decision::Allow
        );
        let mut header_cond = match cond(Field::Header, Operator::Eq, &["ON"]) {
            Expression::Condition(c) => c,
            other => panic!("expected condition, got {other:?}"),
        };
        header_cond.key = Some("x-flag".to_owned());
        let header_rule =
            rule("hdr", all(vec![Expression::Condition(header_cond)]), Action::Challenge);
        // Header values compare case-sensitively unless flagged.
        assert_eq!(
            evaluate_rules(std::slice::from_ref(&header_rule), &view).decision,
            Decision::Allow
        );
        let mut header_cond2 = match &header_rule.expression.children[0] {
            Expression::Condition(c) => c.clone(),
            other => panic!("expected condition, got {other:?}"),
        };
        header_cond2.case_insensitive = true;
        let mut header_rule2 = header_rule.clone();
        header_rule2.expression.children[0] = Expression::Condition(header_cond2);
        assert_eq!(
            evaluate_rules(std::slice::from_ref(&header_rule2), &view).decision,
            Decision::Challenge
        );
    }

    #[test]
    fn glob_regex_query_cookie() {
        let view = req();
        let glob_rule = rule(
            "glob",
            all(vec![cond(Field::Path, Operator::Glob, &["/admin/*"])]),
            Action::Redirect { target: "/login?next={path}".to_owned(), status: 302 },
        );
        assert_eq!(
            evaluate_rules(std::slice::from_ref(&glob_rule), &view).decision,
            Decision::Redirect { target: "/login?next=/admin/panel".to_owned(), status: 302 }
        );
        let mut q = match cond(Field::Query, Operator::Exists, &[]) {
            Expression::Condition(c) => c,
            other => panic!("expected condition, got {other:?}"),
        };
        q.key = Some("debug".to_owned());
        let query_rule = rule("q", all(vec![Expression::Condition(q)]), Action::Log);
        assert_eq!(
            evaluate_rules(std::slice::from_ref(&query_rule), &view).logged_rule_ids,
            vec!["q".to_owned()]
        );
        let regex_rule = rule(
            "re",
            all(vec![cond(Field::UserAgent, Operator::Regex, &["Mozilla/"])]),
            Action::Rewrite { target_path: Some("/v2".to_owned()), headers: BTreeMap::new() },
        );
        assert!(matches!(
            evaluate_rules(std::slice::from_ref(&regex_rule), &view).decision,
            Decision::Rewrite { .. }
        ));
    }

    #[test]
    fn validation_rejects_bad_rules() {
        // Bad CIDR, unknown operator for the field, missing key, bad status.
        let bad_cidr = all(vec![cond(Field::Ip, Operator::InCidr, &["999.0.0.0/24"])]);
        assert!(!validate_rule("x", &bad_cidr, &Action::Allow).is_empty());
        let bad_op = all(vec![cond(Field::Method, Operator::Contains, &["GET"])]);
        assert!(
            validate_rule("x", &bad_op, &Action::Allow)
                .iter()
                .any(|i| i.message.contains("does not accept"))
        );
        let no_key = all(vec![cond(Field::Header, Operator::Exists, &[])]);
        assert!(
            validate_rule("x", &no_key, &Action::Allow)
                .iter()
                .any(|i| i.message.contains("needs a key"))
        );
        let good = all(vec![cond(Field::Path, Operator::StartsWith, &["/admin"])]);
        assert!(
            validate_rule("x", &good, &Action::Block { status: 200, body: String::new() })
                .iter()
                .any(|i| i.message.contains("400"))
        );
        assert!(
            validate_rule("", &good, &Action::Allow).iter().any(|i| i.message.contains("name"))
        );
        assert!(
            validate_rule("x", &all(vec![]), &Action::Allow)
                .iter()
                .any(|i| i.message.contains("tests nothing"))
        );
        let bad_country = all(vec![cond(Field::Country, Operator::Eq, &["NLD"])]);
        assert!(!validate_rule("x", &bad_country, &Action::Allow).is_empty());
        let bad_regex = all(vec![cond(Field::Path, Operator::Regex, &["/("])]);
        assert!(!validate_rule("x", &bad_regex, &Action::Allow).is_empty());
        assert!(validate_rule("x", &good, &Action::Allow).is_empty());
    }

    #[test]
    fn log_only_never_acts_and_describes() {
        let mut r = rule(
            "soft",
            all(vec![cond(Field::Path, Operator::StartsWith, &["/admin"])]),
            Action::Block { status: 403, body: String::new() },
        );
        r.mode = Mode::LogOnly;
        let ev = evaluate_rules(std::slice::from_ref(&r), &req());
        assert_eq!(ev.decision, Decision::Allow);
        assert_eq!(ev.logged_rule_ids, vec!["soft".to_owned()]);
        let text = describe_rule(&r);
        assert!(text.contains("path starts with '/admin'"), "{text}");
        assert!(text.contains("log only") && text.contains("block the request with 403"), "{text}");
    }

    #[test]
    fn normalize_resolves_dot_segments() {
        assert_eq!(normalize_path("/a/../b//c"), "/b/c");
        assert_eq!(normalize_path("/%2e%2e/etc/passwd"), "/etc/passwd");
        assert_eq!(normalize_path("/x/"), "/x/");
        assert_eq!(normalize_path("/"), "/");
    }

    #[test]
    fn geo_table_longest_prefix_wins() {
        let table = GeoTable::parse_csv(
            "cidr,country,continent,asn,hosting\n203.0.0.0/16,DE,EU,64501,true\n203.0.113.0/24,NL,EU,64500,false\nbad,row\n",
        );
        assert_eq!(table.len(), 2);
        assert_eq!(table.skipped(), 1);
        let facts = table.lookup("203.0.113.9".parse().expect("ip"));
        assert_eq!(facts.country.as_deref(), Some("NL"));
        assert!(!facts.hosting);
        let other = table.lookup("203.0.1.9".parse().expect("ip"));
        assert_eq!(other.country.as_deref(), Some("DE"));
        assert!(other.hosting);
    }

    #[test]
    fn evaluator_latency_budget() {
        // P25.S01 acceptance: added latency under the recorded budget.
        // Budget (O-8): p99 below 10 ms per evaluation with 100 rules on
        // the CI runner; the fixture prints its numbers for the record.
        let mut rules: Vec<RuleDefinition> = Vec::new();
        for i in 0..100 {
            rules.push(rule(
                &format!("r{i}"),
                all(vec![
                    cond(Field::Path, Operator::StartsWith, &[&format!("/seg{i}")]),
                    cond(Field::Country, Operator::In, &["NL", "DE"]),
                ]),
                Action::Log,
            ));
        }
        let programs: Vec<Program> =
            rules.iter().map(|r| Program::compile(r.clone()).expect("compiles")).collect();
        let view = req();
        let mut samples = Vec::new();
        for _ in 0..2000 {
            let start = std::time::Instant::now();
            let _ = evaluate(&programs, &view);
            samples.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        samples.sort_by(|a, b| a.partial_cmp(b).expect("number"));
        let p99 = samples[(samples.len() as f64 * 0.99) as usize];
        let p50 = samples[samples.len() / 2];
        eprintln!("edge evaluator over 100 rules: p50={p50:.3}ms p99={p99:.3}ms (budget 10ms)");
        assert!(p99 < 10.0, "p99 {p99}ms over the 10ms budget");
    }
}
