//! Application observability (P23): pure helpers shared by ingest, reports
//! and retention.
//!
//! Everything here is deterministic and I/O-free: hashing of visitor
//! addresses, bot and user-agent classification, error fingerprinting,
//! secret redaction, session-replay masking, route normalisation, funnel
//! arithmetic, ingest budgets, GenAI span recognition, outbound-URL
//! validation for uptime checks, and decoding of OpenTelemetry payloads
//! (both the OTLP/JSON mapping and the protobuf binary a real SDK sends).
//! The database, HTTP and network parts live in the crates that own them.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// One object attribute, as telemetry carries it: a key and a JSON value.
pub type Attrs = Vec<(String, Value)>;

/// A regex that never matches, for the infallible fallback of the
/// constant patterns below: a typo there degrades redaction to a no-op
/// pattern instead of a panic on the ingest path.
fn never_matches() -> regex::Regex {
    // "a^" is a valid regex by construction; the recursion only continues
    // on a regex-engine failure that cannot happen for a constant.
    regex::Regex::new("a^").unwrap_or_else(|_| never_matches())
}

/// An i64 as an f64 through its decimal text: the same rounding as a cast,
/// without the cast (metric counters are the only callers).
fn f64_of_i64(value: i64) -> f64 {
    value.to_string().parse().unwrap_or(0.0)
}

/// A u64 nanosecond timestamp folded into an i64 without wrapping.
fn nano_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// A small u64 (a kind or severity number) folded into an i32.
fn small_i32(value: u64) -> i32 {
    i32::try_from(value).unwrap_or(0)
}

/// A span decoded from an OTLP trace payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpanIn {
    /// Trace identifier, hex.
    pub trace_id: String,
    /// Span identifier, hex.
    pub span_id: String,
    /// Parent span identifier, hex, where there is one.
    pub parent_span_id: Option<String>,
    /// Span name.
    pub name: String,
    /// OTLP span kind number (1 internal, 2 server, 3 client, ...).
    pub kind: i32,
    /// Start, nanoseconds since the epoch.
    pub start_unix_nano: i64,
    /// End, nanoseconds since the epoch.
    pub end_unix_nano: i64,
    /// Attributes.
    pub attributes: Attrs,
    /// Status code number (0 unset, 1 ok, 2 error).
    pub status_code: i32,
    /// Service name from the resource, where given.
    pub service_name: Option<String>,
}

/// One metric data point decoded from an OTLP metrics payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricIn {
    /// Metric name.
    pub name: String,
    /// Unit, where given.
    pub unit: String,
    /// gauge, sum, histogram, exponential_histogram or summary.
    pub kind: String,
    /// Point timestamp, nanoseconds since the epoch.
    pub timestamp_unix_nano: i64,
    /// The point value (a histogram point keeps its sum here).
    pub value: f64,
    /// Histogram point count, where the metric is a histogram.
    pub count: Option<i64>,
    /// Attributes.
    pub attributes: Attrs,
    /// Service name from the resource, where given.
    pub service_name: Option<String>,
}

/// One log record decoded from an OTLP logs payload, or pushed by an agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogIn {
    /// Record timestamp, nanoseconds since the epoch.
    pub timestamp_unix_nano: i64,
    /// OTLP severity number.
    pub severity_number: i32,
    /// Severity text where the sender gave one.
    pub severity_text: String,
    /// The log body as text.
    pub body: String,
    /// Attributes.
    pub attributes: Attrs,
    /// Trace identifier, hex, where the record belongs to a trace.
    pub trace_id: Option<String>,
    /// Span identifier, hex, where known.
    pub span_id: Option<String>,
    /// Service name from the resource, where given.
    pub service_name: Option<String>,
}

/// Hex SHA-256 of text.
pub fn sha256_hex(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
}

/// Hex SHA-256 of bytes.
pub fn sha256_hex_bytes(input: &[u8]) -> String {
    hex::encode(Sha256::digest(input))
}

/// A fresh ingest key: the credential an SDK, script or agent presents.
pub fn new_ingest_key() -> String {
    use rand::Rng;
    let bytes: [u8; 24] = rand::rng().random();
    format!("oxp_{}", hex::encode(bytes))
}

/// Hash a visitor address under the project's salt. The raw address is
/// never stored when hashing is on (the default): only this digest is.
pub fn hash_ip(ip: &str, salt: &str) -> String {
    sha256_hex(&format!("{salt}:{ip}"))
}

/// The cookieless daily visitor identity: address and user agent under the
/// project salt and the calendar day, so the same visitor aggregates for a
/// day and cannot be followed across days without a cookie.
pub fn visitor_hash(ip: &str, user_agent: &str, day: &str, salt: &str) -> String {
    sha256_hex(&format!("{salt}:{day}:{ip}:{user_agent}"))
}

/// Whether an ingest of `incoming` bytes fits a project's budget.
pub fn within_budget(used: i64, budget: i64, incoming: i64) -> bool {
    budget > 0 && used.saturating_add(incoming) <= budget
}

/// Patterns a user agent carries when it is not a person.
const BOT_MARKERS: &[&str] = &[
    "bot",
    "crawler",
    "spider",
    "curl/",
    "wget",
    "python-requests",
    "python-urllib",
    "go-http-client",
    "java/",
    "okhttp",
    "headlesschrome",
    "phantomjs",
    "scrapy",
    "masscan",
    "nmap",
    "zgrab",
    "semrush",
    "ahrefs",
    "mj12bot",
];

/// Whether the user agent reads as generated (bot) traffic. Generated
/// traffic is still recorded, but flagged so reports can exclude it.
pub fn is_bot_user_agent(user_agent: &str) -> bool {
    let ua = user_agent.to_ascii_lowercase();
    BOT_MARKERS.iter().any(|m| ua.contains(m))
}

/// Browser, operating system and device class of a user agent, by the
/// markers each carries. Coarse on purpose: reporting, not fingerprinting.
pub fn parse_user_agent(user_agent: &str) -> (String, String, String) {
    let ua = user_agent.to_ascii_lowercase();
    let browser = if ua.contains("edg/") {
        "edge"
    } else if ua.contains("opr/") || ua.contains("opera") {
        "opera"
    } else if ua.contains("firefox/") {
        "firefox"
    } else if ua.contains("chrome/") || ua.contains("chromium") {
        "chrome"
    } else if ua.contains("safari") {
        "safari"
    } else if ua.contains("bot") || ua.contains("crawler") {
        "bot"
    } else {
        "other"
    };
    let os = if ua.contains("windows") {
        "windows"
    } else if ua.contains("android") {
        "android"
    } else if ua.contains("iphone") || ua.contains("ipad") || ua.contains("ios") {
        "ios"
    } else if ua.contains("mac os") || ua.contains("macintosh") {
        "macos"
    } else if ua.contains("linux") {
        "linux"
    } else {
        "other"
    };
    let device = if ua.contains("mobile") || ua.contains("android") && !ua.contains("tablet") {
        "mobile"
    } else if ua.contains("tablet") || ua.contains("ipad") {
        "tablet"
    } else if browser == "bot" {
        "bot"
    } else {
        "desktop"
    };
    (browser.to_owned(), os.to_owned(), device.to_owned())
}

/// Where a visit came from: the campaign source where given, else the
/// referrer host mapped to a name, else direct.
pub fn traffic_source(referrer: &str, utm_source: &str, utm_medium: &str) -> String {
    let utm = utm_source.trim();
    if !utm.is_empty() {
        return utm.to_ascii_lowercase();
    }
    let host = referrer_host(referrer);
    if host.is_empty() {
        return String::from("direct");
    }
    let known = [
        ("google.", "google"),
        ("bing.", "bing"),
        ("duckduckgo.", "duckduckgo"),
        ("facebook.", "facebook"),
        ("instagram.", "instagram"),
        ("twitter.", "twitter"),
        ("x.com", "x"),
        ("linkedin.", "linkedin"),
        ("github.", "github"),
        ("youtube.", "youtube"),
        ("reddit.", "reddit"),
    ];
    for (marker, name) in known {
        if host.contains(marker) {
            return name.to_owned();
        }
    }
    if utm_medium.trim().eq_ignore_ascii_case("cpc")
        || utm_medium.trim().eq_ignore_ascii_case("ppc")
    {
        return format!("{host} (paid)");
    }
    host
}

/// The host of a referrer URL, without scheme, port or path.
pub fn referrer_host(referrer: &str) -> String {
    let trimmed = referrer.trim();
    let after_scheme = trimmed.split("://").nth(1).unwrap_or(trimmed);
    after_scheme
        .split(['/', '?', '#', ':'])
        .next()
        .unwrap_or_default()
        .trim_start_matches("www.")
        .to_ascii_lowercase()
}

fn numberish() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(
            r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b|\b[0-9a-f]{12,}\b|\b\d{1,3}(?:\.\d{1,3}){3}\b|\b[\w.+-]+@[\w-]+\.[\w.]+\b|\b\d+(?:\.\d+)?\b",
        )
        .unwrap_or_else(|_| never_matches())
    })
}

/// A message with its variable parts (ids, numbers, addresses) folded to
/// `#`, so the same failure raised with different values groups together.
pub fn normalize_message(message: &str) -> String {
    let folded = numberish().replace_all(message, "#");
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Fingerprint an error from its exception type, normalised message,
/// culprit and top stack frames: identical failures land in one group.
pub fn error_fingerprint(
    exception_type: &str,
    message: &str,
    culprit: &str,
    frames: &[String],
) -> String {
    let top: Vec<String> = frames.iter().take(5).cloned().collect();
    sha256_hex(&format!(
        "{}\u{1f}{}\u{1f}{}\u{1f}{}",
        exception_type.trim(),
        normalize_message(message),
        culprit.trim(),
        top.join("\u{1f}")
    ))
}

fn secret_assignment() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r#"(?i)\b(password|passwd|secret|token|api[_-]?key|access[_-]?key|authorization|cookie|session|client[_-]?secret)(\s*[:=]\s*)("[^"]*"|[^\s",;]+)"#).unwrap_or_else(|_| never_matches())
    })
}

fn bearer_token() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"(?i)\bbearer\s+[A-Za-z0-9._~+/\-=]+")
            .unwrap_or_else(|_| never_matches())
    })
}

fn card_number() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"\b(?:\d[ -]?){13,19}\b").unwrap_or_else(|_| never_matches())
    })
}

/// Mask secrets in a log line before it is stored or shown.
///
/// Assignments to password/secret/token-shaped keys, bearer tokens, and
/// card-shaped digit runs. APM-011's redaction, applied at ingest.
pub fn redact_text(text: &str) -> String {
    let assigned = secret_assignment().replace_all(text, |caps: &regex::Captures<'_>| {
        format!("{}{}[redacted]", &caps[1], &caps[2])
    });
    let bearer = bearer_token().replace_all(&assigned, "Bearer [redacted]");
    card_number().replace_all(&bearer, "[redacted-card]").to_string()
}

/// Keys whose values session replay never stores.
const REPLAY_SENSITIVE_KEYS: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "authorization",
    "cookie",
    "session",
    "card",
    "card_number",
    "cardnumber",
    "cvv",
    "cvc",
    "ssn",
    "credit_card",
    "creditcard",
];

fn input_value() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(
            r#"(?i)\bvalue\s*=\s*"[^"]*"|\bvalue\s*=\s*'[^']*'|\bvalue\s*=\s*[^\s>]+"#,
        )
        .unwrap_or_else(|_| never_matches())
    })
}

fn mask_string(value: &str) -> String {
    let mut out = redact_text(value);
    if out.contains('<') {
        // Snapshot HTML (our recorder's outerHTML): a typed value rides in
        // value attributes, so those never survive storage either.
        out = input_value().replace_all(&out, "value=\"[masked]\"").to_string();
    }
    if out != value {
        return out;
    }
    numberish().replace_all(value, "#").to_string()
}

/// Mask a session-replay payload in place, before storage.
///
/// Form field values live in rrweb snapshots (nodes tagged
/// INPUT/TEXTAREA/SELECT) and in incremental input events (source 5),
/// and keys naming a secret never survive. Text a person typed is gone
/// from the stored data, not merely hidden by the player (APM-004).
pub fn mask_replay_events(events: &mut Value) {
    walk_replay(events);
}

fn walk_replay(node: &mut Value) {
    match node {
        Value::Object(map) => {
            let tag =
                map.get("tagName").and_then(Value::as_str).unwrap_or_default().to_ascii_uppercase();
            let is_form = matches!(tag.as_str(), "INPUT" | "TEXTAREA" | "SELECT");
            let source = map.get("source").and_then(Value::as_u64);
            let mut keys: Vec<String> = map.keys().cloned().collect();
            for key in &mut keys {
                let lower = key.to_ascii_lowercase();
                let Some(value) = map.get_mut(key.as_str()) else {
                    continue;
                };
                let sensitive = REPLAY_SENSITIVE_KEYS.contains(&lower.as_str())
                    || is_form && matches!(key.as_str(), "value" | "text" | "checkedValue")
                    || key == "value" && source == Some(5)
                    || key == "attributes" && is_form;
                if sensitive {
                    *value = Value::String(String::from("[masked]"));
                } else {
                    walk_replay(value);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                walk_replay(item);
            }
        }
        Value::String(text) => {
            *text = mask_string(text);
        }
        _ => {}
    }
}

/// Whether span attributes are GenAI (AI-call) telemetry: the `gen_ai.*`
/// semantic conventions, or the older `ai.`/`llm.` spellings.
pub fn is_genai_span(attributes: &Attrs) -> bool {
    attributes.iter().any(|(key, _)| {
        let k = key.to_ascii_lowercase();
        k.starts_with("gen_ai.") || k.starts_with("ai.") || k.starts_with("llm.") || k == "gen_ai"
    })
}

/// Model/token/cost facts pulled from GenAI semantic-convention attributes.
/// Surfaced so an AI call shows which model ran and what it cost (APM-010).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct GenAiInfo {
    /// Model name (`gen_ai.request.model` / `gen_ai.response.model` / legacy).
    pub model: Option<String>,
    /// Input/prompt tokens.
    pub input_tokens: Option<i64>,
    /// Output/completion tokens.
    pub output_tokens: Option<i64>,
    /// Total tokens (explicit, or input + output when both known).
    pub total_tokens: Option<i64>,
    /// Cost in the currency the sender reported, when present.
    pub cost: Option<f64>,
}

fn attr_string(attrs: &Attrs, names: &[&str]) -> Option<String> {
    for name in names {
        if let Some((_, v)) = attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)) {
            let s = match v {
                Value::String(s) if !s.is_empty() => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            };
            if s.is_some() {
                return s;
            }
        }
    }
    None
}

fn attr_i64(attrs: &Attrs, names: &[&str]) -> Option<i64> {
    for name in names {
        if let Some((_, v)) = attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)) {
            let n = match v {
                Value::Number(n) => n
                    .as_i64()
                    .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
                    .or_else(|| {
                        let f = n.as_f64()?;
                        if f.is_finite() && f.fract() == 0.0 {
                            f.to_string().parse::<i64>().ok()
                        } else {
                            None
                        }
                    }),
                Value::String(s) => s.parse::<i64>().ok(),
                _ => None,
            };
            if n.is_some() {
                return n;
            }
        }
    }
    None
}

fn attr_f64(attrs: &Attrs, names: &[&str]) -> Option<f64> {
    for name in names {
        if let Some((_, v)) = attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)) {
            let n = match v {
                Value::Number(n) => n.as_f64(),
                Value::String(s) => s.parse::<f64>().ok(),
                _ => None,
            };
            if n.is_some() {
                return n;
            }
        }
    }
    None
}

/// Convert a JSON object (as stored) into attribute pairs.
pub fn attrs_from_value(v: &Value) -> Attrs {
    match v {
        Value::Object(map) => map.iter().map(|(k, val)| (k.clone(), val.clone())).collect(),
        _ => Vec::new(),
    }
}

/// Extract GenAI model/token/cost facts from span attributes. Returns
/// `None` when the span is not a GenAI span.
pub fn genai_info(attributes: &Attrs) -> Option<GenAiInfo> {
    if !is_genai_span(attributes) {
        return None;
    }
    let model = attr_string(
        attributes,
        &[
            "gen_ai.request.model",
            "gen_ai.response.model",
            "llm.model_name",
            "ai.model.id",
            "ai.model",
            "model",
        ],
    );
    let input_tokens = attr_i64(
        attributes,
        &[
            "gen_ai.usage.input_tokens",
            "gen_ai.usage.prompt_tokens",
            "llm.usage.prompt_tokens",
            "ai.usage.prompt_tokens",
        ],
    );
    let output_tokens = attr_i64(
        attributes,
        &[
            "gen_ai.usage.output_tokens",
            "gen_ai.usage.completion_tokens",
            "llm.usage.completion_tokens",
            "ai.usage.completion_tokens",
        ],
    );
    let total_tokens =
        attr_i64(attributes, &["gen_ai.usage.total_tokens", "llm.usage.total_tokens"]).or_else(
            || match (input_tokens, output_tokens) {
                (Some(i), Some(o)) => Some(i + o),
                _ => None,
            },
        );
    let cost = attr_f64(
        attributes,
        &["gen_ai.usage.cost", "gen_ai.usage.total_cost", "llm.usage.total_cost", "ai.usage.cost"],
    )
    .or_else(|| {
        // compute from explicit input/output cost parts when present
        let input_cost =
            attr_f64(attributes, &["gen_ai.usage.input_cost", "gen_ai.usage.prompt_cost"])?;
        let output_cost =
            attr_f64(attributes, &["gen_ai.usage.output_cost", "gen_ai.usage.completion_cost"])?;
        Some(input_cost + output_cost)
    });
    Some(GenAiInfo { model, input_tokens, output_tokens, total_tokens, cost })
}

/// A path with variable segments folded to `:id`, so request analytics
/// group `/users/42` and `/users/99` as one route (APM-016).
pub fn normalize_route(path: &str) -> String {
    let bare = path.split(['?', '#']).next().unwrap_or(path);
    bare.split('/')
        .map(|seg| {
            if seg.is_empty() {
                seg.to_owned()
            } else if seg.chars().all(|c| c.is_ascii_digit()) || is_uuidish(seg) {
                ":id".to_owned()
            } else {
                seg.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn is_uuidish(seg: &str) -> bool {
    seg.len() >= 8
        && seg.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
        && seg.chars().any(|c| c.is_ascii_alphabetic())
}

/// Funnel arithmetic: how many sequences reach each step, in order. A
/// sequence reaches step N when the steps appear in it in order (each at
/// or after the previous step's place).
pub fn funnel_counts(sequences: &[Vec<String>], steps: &[String]) -> Vec<usize> {
    steps
        .iter()
        .enumerate()
        .map(|(depth, _)| sequences.iter().filter(|seq| reaches(seq, &steps[..=depth])).count())
        .collect()
}

fn reaches(seq: &[String], steps: &[String]) -> bool {
    let mut at = 0usize;
    for step in steps {
        match seq[at..].iter().position(|s| s == step) {
            Some(off) => at += off + 1,
            None => return false,
        }
    }
    true
}

/// Whether a slug is safe to carry in a public URL and a check-in path.
pub fn is_valid_slug(slug: &str) -> bool {
    let s = slug.trim();
    !s.is_empty()
        && s.len() <= 64
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// Validate a URL Oxploy will dial for an uptime check: http/https, a
/// host, no credentials, and no literal metadata/link-local/unspecified/
/// multicast host. The same refuses the notification guard makes.
pub fn validate_outbound_url(raw: &str) -> Result<(), String> {
    use std::net::IpAddr;
    let url = raw.trim();
    let (scheme, rest) = url.split_once("://").ok_or_else(|| "it is not a URL".to_owned())?;
    if !matches!(scheme, "http" | "https") {
        return Err("only http and https URLs can be checked".to_owned());
    }
    if rest.contains('@') {
        return Err("the URL must not carry credentials".to_owned());
    }
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or_default();
    if host.is_empty() {
        return Err("it names no host".to_owned());
    }
    if host.eq_ignore_ascii_case("metadata.google.internal") {
        return Err("it points at a metadata address".to_owned());
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        let refused = match ip {
            IpAddr::V4(v4) => v4.is_link_local() || v4.is_unspecified() || v4.is_multicast(),
            IpAddr::V6(v6) => {
                v6.is_unspecified() || v6.is_multicast() || (v6.segments()[0] & 0xffc0) == 0xfe80
            }
        };
        if refused {
            return Err("it points at a link-local, metadata or unspecified address".to_owned());
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// OTLP/JSON decoding
// ---------------------------------------------------------------------------

fn resource_service(value: &Value) -> Option<String> {
    let attrs = value.get("resource").and_then(|r| r.get("attributes"))?;
    let list = attrs.as_array()?;
    for item in list {
        if item.get("key").and_then(Value::as_str) == Some("service.name") {
            return item
                .get("value")
                .and_then(|v| v.get("stringValue"))
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
    }
    None
}

fn json_any(value: &Value) -> Value {
    if let Some(s) = value.get("stringValue").and_then(Value::as_str) {
        return Value::String(s.to_owned());
    }
    if let Some(b) = value.get("boolValue").and_then(Value::as_bool) {
        return json!(b);
    }
    if let Some(i) = value.get("intValue") {
        return i.clone();
    }
    if let Some(d) = value.get("doubleValue") {
        return d.clone();
    }
    if let Some(arr) =
        value.get("arrayValue").and_then(|a| a.get("values")).and_then(Value::as_array)
    {
        return Value::Array(arr.iter().map(json_any).collect());
    }
    value.clone()
}

fn proto_attrs(list: Option<&Vec<Value>>) -> Attrs {
    let mut out = Vec::new();
    if let Some(items) = list {
        for item in items {
            if let (Some(k), Some(v)) = (item.get("key").and_then(Value::as_str), item.get("value"))
            {
                out.push((k.to_owned(), json_any(v)));
            }
        }
    }
    out
}

fn nano_of(value: &Value, key: &str) -> i64 {
    match value.get(key) {
        Some(Value::String(s)) => s.parse::<i64>().unwrap_or(0),
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        _ => 0,
    }
}

/// Spans from an OTLP/JSON traces body (`resourceSpans`).
pub fn spans_from_json(body: &Value) -> Vec<SpanIn> {
    let mut out = Vec::new();
    let Some(groups) = body.get("resourceSpans").and_then(Value::as_array) else {
        return out;
    };
    for group in groups {
        let service = resource_service(group);
        let Some(scopes) = group.get("scopeSpans").and_then(Value::as_array) else {
            continue;
        };
        for scope in scopes {
            let Some(spans) = scope.get("spans").and_then(Value::as_array) else {
                continue;
            };
            for span in spans {
                let attrs = proto_attrs(span.get("attributes").and_then(Value::as_array));
                out.push(SpanIn {
                    trace_id: span
                        .get("traceId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    span_id: span
                        .get("spanId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    parent_span_id: span
                        .get("parentSpanId")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                    name: span.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    kind: i32::try_from(span.get("kind").and_then(Value::as_i64).unwrap_or(0))
                        .unwrap_or(0),
                    start_unix_nano: nano_of(span, "startTimeUnixNano"),
                    end_unix_nano: nano_of(span, "endTimeUnixNano"),
                    attributes: attrs,
                    status_code: i32::try_from(
                        span.get("status")
                            .and_then(|s| s.get("code"))
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                    )
                    .unwrap_or(0),
                    service_name: service.clone(),
                });
            }
        }
    }
    out
}

/// Metric points from an OTLP/JSON metrics body (`resourceMetrics`).
pub fn metrics_from_json(body: &Value) -> Vec<MetricIn> {
    let mut out = Vec::new();
    let Some(groups) = body.get("resourceMetrics").and_then(Value::as_array) else {
        return out;
    };
    for group in groups {
        let service = resource_service(group);
        let Some(scopes) = group.get("scopeMetrics").and_then(Value::as_array) else {
            continue;
        };
        for scope in scopes {
            let Some(metrics) = scope.get("metrics").and_then(Value::as_array) else {
                continue;
            };
            for metric in metrics {
                let name =
                    metric.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
                let unit =
                    metric.get("unit").and_then(Value::as_str).unwrap_or_default().to_owned();
                for (kind, key) in [
                    ("gauge", "gauge"),
                    ("sum", "sum"),
                    ("histogram", "histogram"),
                    ("exponentialHistogram", "exponentialHistogram"),
                    ("summary", "summary"),
                ] {
                    let Some(points) =
                        metric.get(key).and_then(|m| m.get("dataPoints")).and_then(Value::as_array)
                    else {
                        continue;
                    };
                    for point in points {
                        let attrs = proto_attrs(point.get("attributes").and_then(Value::as_array));
                        let value = point
                            .get("asDouble")
                            .and_then(Value::as_f64)
                            .or_else(|| point.get("asInt").and_then(Value::as_f64))
                            .unwrap_or(0.0);
                        let count = point.get("count").and_then(Value::as_i64);
                        out.push(MetricIn {
                            name: name.clone(),
                            unit: unit.clone(),
                            kind: kind.to_owned(),
                            timestamp_unix_nano: nano_of(point, "timeUnixNano"),
                            value,
                            count,
                            attributes: attrs,
                            service_name: service.clone(),
                        });
                    }
                }
            }
        }
    }
    out
}

/// Log records from an OTLP/JSON logs body (`resourceLogs`).
pub fn logs_from_json(body: &Value) -> Vec<LogIn> {
    let mut out = Vec::new();
    let Some(groups) = body.get("resourceLogs").and_then(Value::as_array) else {
        return out;
    };
    for group in groups {
        let service = resource_service(group);
        let Some(scopes) = group.get("scopeLogs").and_then(Value::as_array) else {
            continue;
        };
        for scope in scopes {
            let Some(records) = scope.get("logRecords").and_then(Value::as_array) else {
                continue;
            };
            for record in records {
                let body_value = record.get("body").map_or_else(|| json!(""), json_any);
                let body_text = match &body_value {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                out.push(LogIn {
                    timestamp_unix_nano: nano_of(record, "timeUnixNano"),
                    severity_number: i32::try_from(
                        record.get("severityNumber").and_then(Value::as_i64).unwrap_or(0),
                    )
                    .unwrap_or(0),
                    severity_text: record
                        .get("severityText")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    body: body_text,
                    attributes: proto_attrs(record.get("attributes").and_then(Value::as_array)),
                    trace_id: record
                        .get("traceId")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                    span_id: record
                        .get("spanId")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                    service_name: service.clone(),
                });
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// OTLP/protobuf decoding (hand wire reader: no codegen dependency)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Wire {
    Varint(u64),
    Fixed64(u64),
    Len(Vec<u8>),
    Fixed32(u32),
}

fn read_varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut value: u64 = 0;
    let mut shift = 0u32;
    loop {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
}

fn parse_fields(bytes: &[u8]) -> Vec<(u32, Wire)> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let Some(tag) = read_varint(bytes, &mut at) else {
            break;
        };
        let field = u32::try_from(tag >> 3).unwrap_or(0);
        match tag & 0x7 {
            0 => {
                let Some(v) = read_varint(bytes, &mut at) else { break };
                out.push((field, Wire::Varint(v)));
            }
            1 => {
                let Some(raw) = bytes.get(at..at + 8) else { break };
                out.push((
                    field,
                    Wire::Fixed64(u64::from_le_bytes(raw.try_into().unwrap_or_default())),
                ));
                at += 8;
            }
            2 => {
                let Some(len) = read_varint(bytes, &mut at) else { break };
                let len = usize::try_from(len).unwrap_or(0);
                let Some(raw) = bytes.get(at..at + len) else { break };
                out.push((field, Wire::Len(raw.to_vec())));
                at += len;
            }
            5 => {
                let Some(raw) = bytes.get(at..at + 4) else { break };
                out.push((
                    field,
                    Wire::Fixed32(u32::from_le_bytes(raw.try_into().unwrap_or_default())),
                ));
                at += 4;
            }
            _ => break,
        }
    }
    out
}

fn fields_of(fields: &[(u32, Wire)], number: u32) -> impl Iterator<Item = &Wire> + '_ {
    fields.iter().filter(move |(n, _)| *n == number).map(|(_, w)| w)
}

fn first_str(fields: &[(u32, Wire)], number: u32) -> String {
    fields_of(fields, number)
        .find_map(|w| match w {
            Wire::Len(b) => String::from_utf8(b.clone()).ok(),
            _ => None,
        })
        .unwrap_or_default()
}

fn first_varint(fields: &[(u32, Wire)], number: u32) -> u64 {
    fields_of(fields, number)
        .find_map(|w| match w {
            Wire::Varint(v) | Wire::Fixed64(v) => Some(*v),
            Wire::Fixed32(v) => Some(u64::from(*v)),
            Wire::Len(_) => None,
        })
        .unwrap_or(0)
}

fn first_fixed64(fields: &[(u32, Wire)], number: u32) -> u64 {
    fields_of(fields, number)
        .find_map(|w| match w {
            Wire::Varint(v) | Wire::Fixed64(v) => Some(*v),
            _ => None,
        })
        .unwrap_or(0)
}

fn sub_fields(wire: &Wire) -> Vec<(u32, Wire)> {
    match wire {
        Wire::Len(b) => parse_fields(b),
        _ => Vec::new(),
    }
}

fn any_value(fields: &[(u32, Wire)]) -> Value {
    for wire in fields_of(fields, 1) {
        if let Wire::Len(b) = wire {
            return Value::String(String::from_utf8_lossy(b).into_owned());
        }
    }
    for wire in fields_of(fields, 2) {
        if let Wire::Varint(v) = wire {
            return json!(*v != 0);
        }
    }
    for wire in fields_of(fields, 3) {
        if let Wire::Varint(v) = wire {
            return json!(nano_i64(*v));
        }
    }
    for wire in fields_of(fields, 4) {
        if let Wire::Fixed64(v) = wire {
            return json!(f64::from_bits(*v));
        }
    }
    if let Some(wire) = fields_of(fields, 5).next() {
        let inner = sub_fields(wire);
        let items: Vec<Value> = fields_of(&inner, 1)
            .map(|w| match w {
                Wire::Len(b) => any_value(&parse_fields(b)),
                _ => Value::Null,
            })
            .collect();
        return Value::Array(items);
    }
    if let Some(wire) = fields_of(fields, 6).next() {
        let inner = sub_fields(wire);
        let mut map = serde_json::Map::new();
        for kv in fields_of(&inner, 1) {
            let f = sub_fields(kv);
            let key = first_str(&f, 1);
            let val = fields_of(&f, 2).next().map_or(Value::Null, |w| any_value(&sub_fields(w)));
            map.insert(key, val);
        }
        return Value::Object(map);
    }
    Value::Null
}

fn kv_attrs(fields: &[(u32, Wire)], number: u32) -> Attrs {
    let mut out = Vec::new();
    for wire in fields_of(fields, number) {
        let f = sub_fields(wire);
        let key = first_str(&f, 1);
        let value = fields_of(&f, 2).next().map_or(Value::Null, |w| any_value(&sub_fields(w)));
        if !key.is_empty() {
            out.push((key, value));
        }
    }
    out
}

fn resource_attrs(fields: &[(u32, Wire)]) -> BTreeMap<String, Value> {
    let mut map = BTreeMap::new();
    for wire in fields_of(fields, 1) {
        let resource = sub_fields(wire);
        for (k, v) in kv_attrs(&resource, 1) {
            map.insert(k, v);
        }
    }
    map
}

fn hex_of(wire: Option<&Wire>) -> String {
    match wire {
        Some(Wire::Len(b)) => hex::encode(b),
        _ => String::new(),
    }
}

/// Spans from an OTLP/protobuf traces body.
pub fn spans_from_proto(bytes: &[u8]) -> Vec<SpanIn> {
    let mut out = Vec::new();
    for group_wire in fields_of(&parse_fields(bytes), 1) {
        let group = sub_fields(group_wire);
        let attrs = resource_attrs(&group);
        let service = attrs.get("service.name").and_then(Value::as_str).map(str::to_owned);
        for scope_wire in fields_of(&group, 2) {
            let scope = sub_fields(scope_wire);
            for span_wire in fields_of(&scope, 2) {
                let span = sub_fields(span_wire);
                let parent = hex_of(fields_of(&span, 4).next());
                out.push(SpanIn {
                    trace_id: hex_of(fields_of(&span, 1).next()),
                    span_id: hex_of(fields_of(&span, 2).next()),
                    parent_span_id: if parent.is_empty() { None } else { Some(parent) },
                    name: first_str(&span, 5),
                    kind: small_i32(first_varint(&span, 6)),
                    start_unix_nano: nano_i64(first_fixed64(&span, 7)),
                    end_unix_nano: nano_i64(first_fixed64(&span, 8)),
                    attributes: kv_attrs(&span, 9),
                    status_code: fields_of(&span, 15)
                        .next()
                        .map_or(0, |w| small_i32(first_varint(&sub_fields(w), 3))),
                    service_name: service.clone(),
                });
            }
        }
    }
    out
}

fn number_point(
    fields: &[(u32, Wire)],
    name: &str,
    unit: &str,
    kind: &str,
    service: &Option<String>,
    out: &mut Vec<MetricIn>,
) {
    let mut value = 0.0f64;
    for wire in fields_of(fields, 4) {
        if let Wire::Fixed64(v) = wire {
            value = f64::from_bits(*v);
        }
    }
    for wire in fields_of(fields, 6) {
        if let Wire::Fixed64(v) = wire {
            value = f64_of_i64(nano_i64(*v));
        }
    }
    out.push(MetricIn {
        name: name.to_owned(),
        unit: unit.to_owned(),
        kind: kind.to_owned(),
        timestamp_unix_nano: nano_i64(first_fixed64(fields, 3)),
        value,
        count: Some(nano_i64(first_fixed64(fields, 4))),
        attributes: kv_attrs(fields, 7),
        service_name: service.clone(),
    });
}

/// Metric points from an OTLP/protobuf metrics body.
pub fn metrics_from_proto(bytes: &[u8]) -> Vec<MetricIn> {
    let mut out = Vec::new();
    for group_wire in fields_of(&parse_fields(bytes), 1) {
        let group = sub_fields(group_wire);
        let attrs = resource_attrs(&group);
        let service = attrs.get("service.name").and_then(Value::as_str).map(str::to_owned);
        for scope_wire in fields_of(&group, 2) {
            let scope = sub_fields(scope_wire);
            for metric_wire in fields_of(&scope, 2) {
                let metric = sub_fields(metric_wire);
                let name = first_str(&metric, 1);
                let unit = first_str(&metric, 3);
                for (kind, field) in [
                    ("gauge", 5),
                    ("sum", 7),
                    ("histogram", 9),
                    ("exponential_histogram", 10),
                    ("summary", 11),
                ] {
                    for data_wire in fields_of(&metric, field) {
                        let data = sub_fields(data_wire);
                        for point_wire in fields_of(&data, 1) {
                            let point = sub_fields(point_wire);
                            if kind == "gauge" || kind == "sum" {
                                number_point(&point, &name, &unit, kind, &service, &mut out);
                            } else {
                                let sum = fields_of(&point, 5).find_map(|w| match w {
                                    Wire::Fixed64(v) => Some(f64::from_bits(*v)),
                                    _ => None,
                                });
                                out.push(MetricIn {
                                    name: name.clone(),
                                    unit: unit.clone(),
                                    kind: kind.to_owned(),
                                    timestamp_unix_nano: nano_i64(first_fixed64(&point, 3)),
                                    value: sum.unwrap_or(0.0),
                                    count: Some(nano_i64(first_fixed64(&point, 4))),
                                    attributes: kv_attrs(
                                        &point,
                                        if kind == "histogram" { 9 } else { 7 },
                                    ),
                                    service_name: service.clone(),
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// Log records from an OTLP/protobuf logs body.
pub fn logs_from_proto(bytes: &[u8]) -> Vec<LogIn> {
    let mut out = Vec::new();
    for group_wire in fields_of(&parse_fields(bytes), 1) {
        let group = sub_fields(group_wire);
        let attrs = resource_attrs(&group);
        let service = attrs.get("service.name").and_then(Value::as_str).map(str::to_owned);
        for scope_wire in fields_of(&group, 2) {
            let scope = sub_fields(scope_wire);
            for record_wire in fields_of(&scope, 2) {
                let record = sub_fields(record_wire);
                let body_value =
                    fields_of(&record, 5).next().map_or(Value::Null, |w| any_value(&sub_fields(w)));
                let body_text = match &body_value {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                let trace = hex_of(fields_of(&record, 9).next());
                let span = hex_of(fields_of(&record, 10).next());
                out.push(LogIn {
                    timestamp_unix_nano: nano_i64(first_fixed64(&record, 1)),
                    severity_number: small_i32(first_varint(&record, 2)),
                    severity_text: first_str(&record, 3),
                    body: body_text,
                    attributes: kv_attrs(&record, 6),
                    trace_id: if trace.is_empty() { None } else { Some(trace) },
                    span_id: if span.is_empty() { None } else { Some(span) },
                    service_name: service.clone(),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visitor_hash_rotates_daily_and_hides_the_ip() {
        let a = visitor_hash("203.0.113.7", "ua", "2026-12-16", "salt");
        let b = visitor_hash("203.0.113.7", "ua", "2026-12-17", "salt");
        assert_ne!(a, b);
        assert!(!a.contains("203.0.113.7") && a.len() == 64);
        assert_ne!(hash_ip("203.0.113.7", "one"), hash_ip("203.0.113.7", "two"));
    }

    #[test]
    fn bots_are_flagged_and_people_are_not() {
        assert!(is_bot_user_agent("Mozilla/5.0 (compatible; Googlebot/2.1)"));
        assert!(is_bot_user_agent("curl/8.0"));
        assert!(!is_bot_user_agent("Mozilla/5.0 Chrome/120.0 Safari/537.36"));
        let (browser, os, device) =
            parse_user_agent("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0) Mobile Safari");
        assert_eq!(browser, "safari");
        assert_eq!(os, "ios");
        assert_eq!(device, "mobile");
    }

    #[test]
    fn sources_from_utm_referrer_and_direct() {
        assert_eq!(traffic_source("", "", ""), "direct");
        assert_eq!(traffic_source("https://www.google.com/search?q=x", "", ""), "google");
        assert_eq!(traffic_source("https://example.org/page", "Newsletter", ""), "newsletter");
        assert_eq!(traffic_source("https://blog.example.org/a", "", ""), "blog.example.org");
    }

    #[test]
    fn fingerprints_group_the_same_failure_with_different_values() {
        let frames = vec!["app.py:42".to_owned()];
        let one = error_fingerprint(
            "ValueError",
            "user 42 at 10.0.0.1 failed 3 times",
            "app.py",
            &frames,
        );
        let two = error_fingerprint(
            "ValueError",
            "user 99 at 10.0.0.2 failed 7 times",
            "app.py",
            &frames,
        );
        assert_eq!(one, two);
        let other =
            error_fingerprint("KeyError", "user 42 at 10.0.0.1 failed 3 times", "app.py", &frames);
        assert_ne!(one, other);
    }

    #[test]
    fn redaction_masks_secrets_bearers_and_cards_but_keeps_the_line() {
        let out = redact_text(
            "login password=hunter2 token: abc123 Bearer eyJ.foo.bar card 4111 1111 1111 1111 ok",
        );
        assert!(
            !out.contains("hunter2")
                && !out.contains("abc123")
                && !out.contains("eyJ.foo.bar")
                && !out.contains("4111")
        );
        assert!(out.contains("login") && out.contains("ok"));
    }

    #[test]
    fn replay_masking_removes_typed_form_values() {
        let mut events = json!([
            {"type": 2, "data": {"node": {"tagName": "INPUT", "attributes": {"value": "sekrit"}, "value": "sekrit", "text": "sekrit"}}},
            {"type": 3, "data": {"source": 5, "value": "typed too"}},
            {"type": 3, "data": {"source": 2, "text": "hello world"}}
        ]);
        mask_replay_events(&mut events);
        let text = events.to_string();
        assert!(!text.contains("sekrit") && !text.contains("typed too"), "stored: {text}");
        assert!(text.contains("hello world"));
    }

    #[test]
    fn routes_fold_ids_but_keep_shape() {
        assert_eq!(normalize_route("/users/42/posts/9?x=1"), "/users/:id/posts/:id");
        assert_eq!(normalize_route("/health"), "/health");
    }

    #[test]
    fn funnel_counts_ordered_reach() {
        let seqs = vec![
            vec!["view".into(), "signup".into(), "pay".into()],
            vec!["view".into(), "pay".into()],
            vec!["view".into(), "signup".into()],
            vec!["signup".into()],
        ];
        let steps = vec!["view".into(), "signup".into(), "pay".into()];
        assert_eq!(funnel_counts(&seqs, &steps), vec![3, 2, 1]);
    }

    #[test]
    fn budgets_refuse_over_the_cap() {
        assert!(within_budget(90, 100, 10));
        assert!(!within_budget(90, 100, 11));
        assert!(!within_budget(0, 0, 1));
    }

    #[test]
    fn genai_and_url_rules() {
        assert!(is_genai_span(&vec![("gen_ai.system".into(), json!("openai"))]));
        assert!(!is_genai_span(&vec![("http.method".into(), json!("GET"))]));
        assert!(validate_outbound_url("https://example.com/health").is_ok());
        assert!(validate_outbound_url("http://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_outbound_url("file:///etc/passwd").is_err());
        assert!(validate_outbound_url("https://user:pass@example.com/").is_err());
    }

    #[test]
    fn genai_info_extracts_model_tokens_and_cost() {
        let attrs = vec![
            ("gen_ai.system".into(), json!("openai")),
            ("gen_ai.request.model".into(), json!("gpt-4.1")),
            ("gen_ai.usage.input_tokens".into(), json!(120)),
            ("gen_ai.usage.output_tokens".into(), json!(30)),
            ("gen_ai.usage.cost".into(), json!(0.0042)),
        ];
        let info = genai_info(&attrs).unwrap_or_default();
        assert_eq!(info.model.as_deref(), Some("gpt-4.1"));
        assert_eq!(info.input_tokens, Some(120));
        assert_eq!(info.output_tokens, Some(30));
        assert_eq!(info.total_tokens, Some(150));
        assert_eq!(info.cost, Some(0.0042));

        // total computed when missing; legacy names accepted
        let legacy = vec![
            ("llm.model_name".into(), json!("claude-3")),
            ("gen_ai.usage.prompt_tokens".into(), json!(10)),
            ("gen_ai.usage.completion_tokens".into(), json!(5)),
        ];
        let info = genai_info(&legacy).unwrap_or_default();
        assert_eq!(info.model.as_deref(), Some("claude-3"));
        assert_eq!(info.total_tokens, Some(15));
        assert!(info.cost.is_none());

        assert!(genai_info(&vec![("http.method".into(), json!("GET"))]).is_none());
    }

    fn len_field(number: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![u8::try_from(number << 3 | 2).unwrap_or(0)];
        out.push(u8::try_from(payload.len()).unwrap_or(0));
        out.extend_from_slice(payload);
        out
    }

    fn str_field(number: u32, text: &str) -> Vec<u8> {
        len_field(number, text.as_bytes())
    }

    fn fixed64_field(number: u32, value: u64) -> Vec<u8> {
        let mut out = vec![u8::try_from(number << 3 | 1).unwrap_or(0)];
        out.extend_from_slice(&value.to_le_bytes());
        out
    }

    #[test]
    fn protobuf_trace_round_trips() {
        // Span: trace_id=1, span_id=2, name=5, start=7, end=8.
        let mut span = Vec::new();
        span.extend(len_field(1, &[0xaa; 16]));
        span.extend(len_field(2, &[0xbb; 8]));
        span.extend(str_field(5, "GET /"));
        span.extend(fixed64_field(7, 100));
        span.extend(fixed64_field(8, 250));
        // ScopeSpans: spans=2. ResourceSpans: scope_spans=2.
        let mut scope = Vec::new();
        scope.extend(len_field(2, &span));
        let mut group = Vec::new();
        group.extend(len_field(2, &scope));
        // ExportTraceServiceRequest: resource_spans=1.
        let mut body = Vec::new();
        body.extend(len_field(1, &group));
        let spans = spans_from_proto(&body);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].name, "GET /");
        assert_eq!(spans[0].start_unix_nano, 100);
        assert_eq!(spans[0].end_unix_nano, 250);
        assert_eq!(spans[0].trace_id.len(), 32);
    }

    #[test]
    fn json_trace_and_log_decoding() {
        let body = json!({
            "resourceSpans": [{
                "resource": {"attributes": [{"key": "service.name", "value": {"stringValue": "api"}}]},
                "scopeSpans": [{"spans": [{
                    "traceId": "aa", "spanId": "bb", "name": "chat",
                    "startTimeUnixNano": "10", "endTimeUnixNano": "40",
                    "attributes": [{"key": "gen_ai.system", "value": {"stringValue": "openai"}}],
                    "status": {"code": 2}
                }]}]
            }]
        });
        let spans = spans_from_json(&body);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].service_name.as_deref(), Some("api"));
        assert!(is_genai_span(&spans[0].attributes));
        let logs = logs_from_json(&json!({
            "resourceLogs": [{"scopeLogs": [{"logRecords": [{
                "severityNumber": 17, "severityText": "ERROR",
                "body": {"stringValue": "boom"}
            }]}]}]
        }));
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].body, "boom");
    }
}
