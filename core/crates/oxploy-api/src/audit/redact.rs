use serde_json::{Map, Value, json};

const MARKER: &str = "[redacted]";
const LIMIT: usize = 64;
const TEXT_LIMIT: usize = 200;

const SECRET: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "credential",
    "private",
    "cookie",
    "header",
    "webhook",
    "accesskey",
    "apikey",
    "salt",
    "backupcodes",
];

const SHOWN: &[&str] = &[
    "name",
    "firstname",
    "lastname",
    "appname",
    "description",
    "type",
    "status",
    "role",
    "host",
    "domain",
    "path",
    "branch",
    "repository",
    "owner",
    "title",
    "email",
    "region",
    "bucket",
    "dockerimage",
    "image",
    "buildtype",
    "sourcetype",
    "schedule",
    "cronexpression",
    "timezone",
    "certificatetype",
    "applicationstatus",
    "composestatus",
    "composetype",
    "scopes",
    "projectids",
    "serviceids",
    "limitprojects",
    "limitservices",
    "serviceaccess",
];

const IGNORED: &[&str] = &["updatedat", "lastactiveat", "lastrequest", "requestcount", "remaining"];

fn normalized(field: &str) -> String {
    field.chars().filter(|c| *c != '_').map(|c| c.to_ascii_lowercase()).collect()
}

fn scrub(field: &str, value: &Value) -> Value {
    let key = normalized(field);
    let secret = SECRET.iter().any(|word| key.contains(word));
    match value {
        Value::Null => Value::Null,
        _ if secret => json!(MARKER),
        Value::Bool(_) | Value::Number(_) => value.clone(),
        Value::String(text) => {
            let shown =
                SHOWN.contains(&key.as_str()) || key.ends_with("id") || key.ends_with("ids");
            if text.is_empty() || (shown && !(text.contains("://") && text.contains('@'))) {
                json!(text.chars().take(TEXT_LIMIT).collect::<String>())
            } else {
                json!(MARKER)
            }
        }
        Value::Array(items) => {
            Value::Array(items.iter().take(LIMIT).map(|item| scrub(field, item)).collect())
        }
        Value::Object(map) => {
            Value::Object(map.iter().take(LIMIT).map(|(k, v)| (k.clone(), scrub(k, v))).collect())
        }
    }
}

pub fn diff(before: &Map<String, Value>, after: &Map<String, Value>) -> Vec<Value> {
    after
        .iter()
        .filter(|(field, _)| !IGNORED.contains(&normalized(field).as_str()))
        .filter(|(field, value)| before.get(*field) != Some(*value))
        .take(LIMIT)
        .map(|(field, value)| {
            let old = before.get(field).map_or(Value::Null, |old| scrub(field, old));
            json!({ "field": field, "old": old, "new": scrub(field, value) })
        })
        .collect()
}

pub fn from_body(body: &Map<String, Value>) -> Vec<Value> {
    body.iter()
        .take(LIMIT)
        .map(|(field, value)| json!({ "field": field, "old": null, "new": scrub(field, value) }))
        .collect()
}
