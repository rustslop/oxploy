//! Template helper / utility functions.
//!
//! Maps to: dokploy/packages/server/src/templates/index.ts
//! Provides generators for random domains, passwords, hashes,
//! base64 strings, UUIDs, timestamps, ports, usernames, emails, and JWTs.

use std::collections::HashMap;
use std::hash::BuildHasher;

use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine};
use fake::Fake;
use fake::faker::internet::en::{FreeEmail, Username};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use rand::Rng;
use serde_json;
use tracing::warn;

/// Schema context passed to helper functions.
#[derive(Debug, Clone)]
pub struct Schema {
    /// Server IP address.
    pub server_ip: String,
    /// Project name slug.
    pub project_name: String,
}

/// Generate a random domain using sslip.io.
///
/// Format: `{projectName}-{hex}{ip-dashed}.sslip.io`
pub fn generate_random_domain(schema: &Schema) -> String {
    let random_bytes: [u8; 3] = rand::rng().random();
    let hex = hex::encode(random_bytes);
    let slug_ip = schema.server_ip.replace(['.', ':'], "-");
    let max_len = 40;
    let truncated = if schema.project_name.len() > max_len {
        &schema.project_name[..max_len]
    } else {
        &schema.project_name
    };
    format!("{truncated}-{hex}{slug_ip}.sslip.io")
}

/// Generate a random alphanumeric hash of the given character length.
pub fn generate_hash(length: usize) -> String {
    let byte_len = length.div_ceil(2);
    let random_bytes: [u8; 128] = rand::rng().random();
    let hex_str = hex::encode(&random_bytes[..byte_len]);
    if hex_str.len() > length {
        hex_str[..length].to_owned()
    } else {
        hex_str
    }
}

/// Generate a random alphanumeric password.
pub fn generate_password(length: usize) -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::rng();
    (0..length)
        .map(|_| {
            let idx = rng.random_range(0..CHARS.len());
            CHARS[idx] as char
        })
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Generate a random base64-encoded string from `bytes` random bytes.
pub fn generate_base64(bytes: usize) -> String {
    let random_bytes: [u8; 256] = rand::rng().random();
    BASE64_STANDARD.encode(&random_bytes[..bytes])
}

/// Generate a random UUID v4.
pub fn generate_uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Generate the current timestamp in milliseconds.
pub fn generate_timestamp_ms() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_millis().to_string(),
        Err(e) => {
            warn!("system clock error: {e}");
            "0".to_owned()
        }
    }
}

/// Generate the current timestamp in seconds.
pub fn generate_timestamp_s() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_secs().to_string(),
        Err(e) => {
            warn!("system clock error: {e}");
            "0".to_owned()
        }
    }
}

/// Parse an ISO-8601 date string to a Unix timestamp in seconds.
pub fn parse_timestamp_s(date_str: &str) -> String {
    if let Ok(tm) =
        time::OffsetDateTime::parse(date_str, &time::format_description::well_known::Rfc3339)
    {
        return tm.unix_timestamp().to_string();
    }
    // Try date-only format like "2025-01-01"
    let padded = if date_str.len() == 10 {
        format!("{date_str}T00:00:00Z")
    } else {
        date_str.to_owned()
    };
    if let Ok(tm) =
        time::OffsetDateTime::parse(&padded, &time::format_description::well_known::Rfc3339)
    {
        return tm.unix_timestamp().to_string();
    }
    date_str.to_owned()
}

/// Parse an ISO-8601 date string to a Unix timestamp in milliseconds.
pub fn parse_timestamp_ms(date_str: &str) -> String {
    if let Ok(tm) =
        time::OffsetDateTime::parse(date_str, &time::format_description::well_known::Rfc3339)
    {
        return (tm.unix_timestamp_nanos() / 1_000_000).to_string();
    }
    let padded = if date_str.len() == 10 {
        format!("{date_str}T00:00:00Z")
    } else {
        date_str.to_owned()
    };
    if let Ok(tm) =
        time::OffsetDateTime::parse(&padded, &time::format_description::well_known::Rfc3339)
    {
        return (tm.unix_timestamp_nanos() / 1_000_000).to_string();
    }
    date_str.to_owned()
}

/// Generate a random port (1024..65535).
pub fn generate_random_port() -> String {
    rand::rng().random_range(1024..65535).to_string()
}

/// Generate a random username.
pub fn generate_username() -> String {
    Username().fake::<String>().to_ascii_lowercase()
}

/// Generate a random email address.
pub fn generate_email() -> String {
    FreeEmail().fake::<String>().to_ascii_lowercase()
}

/// Options for JWT generation.
#[derive(Debug, Clone, Default)]
pub struct GenerateJwtOptions {
    /// If set, generate `length` random hex bytes instead of a real JWT.
    pub length: Option<usize>,
    /// HMAC secret. Random 32 bytes if `None`.
    pub secret: Option<String>,
    /// Custom claims payload. Defaults to `{iss: "oxploy", iat, exp}`.
    pub payload: Option<serde_json::Value>,
}

/// JWT helper result.
#[derive(Debug, Clone)]
pub struct JwtResult {
    /// The encoded JWT string.
    pub token: String,
}

/// Generate a JWT token.
///
/// If `options.length` is set, returns `length` random hex bytes instead.
/// Otherwise produces an HS256 JWT with the given secret and payload.
pub fn generate_jwt(options: GenerateJwtOptions) -> JwtResult {
    if let Some(length) = options.length {
        let random_bytes: [u8; 256] = rand::rng().random();
        return JwtResult {
            token: hex::encode(&random_bytes[..length]),
        };
    }

    let secret = options
        .secret
        .unwrap_or_else(|| hex::encode(rand::rng().random::<[u8; 32]>()));

    let mut payload = options
        .payload
        .unwrap_or_else(|| serde_json::json!({}));
    if payload.get("iss").is_none() {
        payload["iss"] = serde_json::json!("oxploy");
    }
    if payload.get("iat").is_none() {
        match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => {
                payload["iat"] = serde_json::json!(d.as_secs());
            }
            Err(e) => warn!("system clock error in JWT iat: {e}"),
        }
    }
    if payload.get("exp").is_none() {
        // Default expiry: 2030-01-01T00:00:00Z
        payload["exp"] = serde_json::json!(1_893_456_000_i64);
    }

    let header = Header::new(Algorithm::HS256);
    let key = EncodingKey::from_secret(secret.as_bytes());

    jsonwebtoken::encode(&header, &payload, &key)
        .map_or_else(|_| JwtResult { token: String::new() }, |token| JwtResult { token })
}

/// Process a single string value, replacing `${...}` placeholders.
///
/// First pass replaces helper function calls (`${domain}`, `${base64:32}`, etc.).
/// Second pass replaces any remaining `${var}` references from the variables map.
pub fn process_value<S: BuildHasher>(
    value: &str,
    variables: &HashMap<String, String, S>,
    schema: &Schema,
) -> String {
    let re = match regex::Regex::new(r"\$\{([^}]+)\}") {
        Ok(r) => r,
        Err(e) => {
            warn!("failed to compile placeholder regex: {e}");
            return value.to_owned();
        }
    };

    // First pass: replace helper functions and variable references
    let mut result = String::with_capacity(value.len());
    let mut last_end = 0;

    for cap in re.captures_iter(value) {
        let Some(full_match) = cap.get(0) else {
            continue;
        };
        let Some(var_name_match) = cap.get(1) else {
            continue;
        };
        let var_name = var_name_match.as_str();

        result.push_str(&value[last_end..full_match.start()]);
        let replacement = resolve_placeholder(var_name, variables, schema);
        result.push_str(&replacement);
        last_end = full_match.end();
    }
    result.push_str(&value[last_end..]);

    // Second pass: replace any remaining ${var} references
    let re2 = match regex::Regex::new(r"\$\{([^}]+)\}") {
        Ok(r) => r,
        Err(e) => {
            warn!("failed to compile placeholder regex (pass 2): {e}");
            return result;
        }
    };
    let mut final_result = String::with_capacity(result.len());
    let mut last_end = 0;

    for cap in re2.captures_iter(&result) {
        let Some(full_match) = cap.get(0) else {
            continue;
        };
        let Some(var_name_match) = cap.get(1) else {
            continue;
        };
        let var_name = var_name_match.as_str();

        final_result.push_str(&result[last_end..full_match.start()]);

        if let Some(val) = variables.get(var_name) {
            final_result.push_str(val);
        } else {
            final_result.push_str(full_match.as_str());
        }

        last_end = full_match.end();
    }
    final_result.push_str(&result[last_end..]);

    final_result
}

/// Resolve a single `${...}` placeholder name.
fn resolve_placeholder<S: BuildHasher>(
    var_name: &str,
    variables: &HashMap<String, String, S>,
    schema: &Schema,
) -> String {
    match var_name {
        "domain" => generate_random_domain(schema),
        "base64" => generate_base64(32),
        s if s.starts_with("base64:") => {
            let length = s[7..].parse::<usize>().unwrap_or(32);
            generate_base64(length)
        }
        "password" => generate_password(16),
        s if s.starts_with("password:") => {
            let length = s[9..].parse::<usize>().unwrap_or(16);
            generate_password(length)
        }
        "hash" => generate_hash(8),
        s if s.starts_with("hash:") => {
            let length = s[5..].parse::<usize>().unwrap_or(8);
            generate_hash(length)
        }
        "uuid" => generate_uuid(),
        "timestamp" | "timestampms" => generate_timestamp_ms(),
        "timestamps" => generate_timestamp_s(),
        s if s.starts_with("timestampms:") => parse_timestamp_ms(&s[12..]),
        s if s.starts_with("timestamps:") => parse_timestamp_s(&s[11..]),
        "randomPort" => generate_random_port(),
        "jwt" => generate_jwt(GenerateJwtOptions::default()).token,
        s if s.starts_with("jwt:") => {
            let params: Vec<&str> = s[4..].split(':').collect();
            if params.len() == 1 {
                if let Ok(length) = params[0].parse::<usize>() {
                    return generate_jwt(GenerateJwtOptions {
                        length: Some(length),
                        ..Default::default()
                    })
                    .token;
                }
                // Single param that is not a number: treat as secret name
                let secret = variables
                    .get(params[0])
                    .cloned()
                    .unwrap_or_else(|| params[0].to_owned());
                return generate_jwt(GenerateJwtOptions {
                    secret: Some(secret),
                    ..Default::default()
                })
                .token;
            }
            // Two params: secret:payload
            let secret_name = params[0];
            let payload_name = params[1];
            let secret = variables
                .get(secret_name)
                .cloned()
                .unwrap_or_else(|| secret_name.to_owned());

            let payload_str = variables
                .get(payload_name)
                .cloned()
                .unwrap_or_else(|| payload_name.to_owned());

            let trimmed = payload_str.trim();
            let payload = if trimmed.starts_with('{') && trimmed.ends_with('}') {
                serde_json::from_str(trimmed).ok()
            } else {
                None
            };

            generate_jwt(GenerateJwtOptions {
                secret: Some(secret),
                payload,
                ..Default::default()
            })
            .token
        }
        "username" => generate_username(),
        "email" => generate_email(),
        other => variables
            .get(other)
            .cloned()
            .unwrap_or_else(|| format!("${{{other}}}")),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn test_schema() -> Schema {
        Schema {
            server_ip: "192.168.1.1".to_string(),
            project_name: "myproject".to_string(),
        }
    }

    #[test]
    fn generate_random_domain_contains_sslip_io() {
        let schema = test_schema();
        let domain = generate_random_domain(&schema);
        assert!(domain.ends_with(".sslip.io"));
        assert!(domain.contains("myproject"));
        assert!(domain.contains("192-168-1-1"));
    }

    #[test]
    fn generate_random_domain_truncates_long_project_name() {
        let schema = Schema {
            server_ip: "10.0.0.1".to_string(),
            project_name: "a".repeat(60),
        };
        let domain = generate_random_domain(&schema);
        // Should not exceed reasonable domain length
        assert!(domain.len() < 120);
        assert!(domain.ends_with(".sslip.io"));
    }

    #[test]
    fn generate_random_domain_replaces_ipv6_colons() {
        let schema = Schema {
            server_ip: "::1".to_string(),
            project_name: "test".to_string(),
        };
        let domain = generate_random_domain(&schema);
        assert!(!domain.contains(':'));
        assert!(domain.contains("-1"));
    }

    #[test]
    fn generate_hash_correct_length() {
        for len in [4, 8, 16, 32, 64] {
            let hash = generate_hash(len);
            assert_eq!(hash.len(), len, "expected length {len} for hash: {hash}");
        }
    }

    #[test]
    fn generate_hash_is_hex() {
        let hash = generate_hash(32);
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn generate_password_correct_length() {
        for len in [8, 16, 32, 64] {
            let pw = generate_password(len);
            assert_eq!(pw.len(), len);
        }
    }

    #[test]
    fn generate_password_is_lowercase_alphanumeric() {
        let pw = generate_password(64);
        assert!(pw.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
    }

    #[test]
    fn generate_base64_produces_valid_base64() {
        let b64 = generate_base64(32);
        assert!(BASE64_STANDARD.decode(&b64).is_ok());
    }

    #[test]
    fn generate_uuid_is_valid_format() {
        let uuid = generate_uuid();
        assert_eq!(uuid.len(), 36); // 8-4-4-4-12 with dashes
        assert_eq!(uuid.chars().filter(|c| *c == '-').count(), 4);
    }

    #[test]
    fn generate_timestamp_ms_is_numeric() {
        let ts = generate_timestamp_ms();
        assert!(ts.chars().all(|c| c.is_ascii_digit()));
        assert!(ts.len() >= 13); // ms since epoch should be 13+ digits
    }

    #[test]
    fn generate_timestamp_s_is_numeric() {
        let ts = generate_timestamp_s();
        assert!(ts.chars().all(|c| c.is_ascii_digit()));
        assert!(ts.len() >= 10);
    }

    #[test]
    fn parse_timestamp_s_from_rfc3339() {
        let ts = parse_timestamp_s("2025-01-01T00:00:00Z");
        assert!(ts.chars().all(|c| c.is_ascii_digit()));
        assert_ne!(ts, "2025-01-01T00:00:00Z"); // should be converted
    }

    #[test]
    fn parse_timestamp_s_from_date_only() {
        let ts = parse_timestamp_s("2025-06-15");
        assert!(ts.chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn parse_timestamp_s_passthrough_on_invalid() {
        let ts = parse_timestamp_s("not-a-date");
        assert_eq!(ts, "not-a-date");
    }

    #[test]
    fn parse_timestamp_ms_from_rfc3339() {
        let ts = parse_timestamp_ms("2025-01-01T00:00:00Z");
        assert!(ts.chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn generate_random_port_in_range() {
        for _ in 0..20 {
            let port = generate_random_port();
            let port_num: u16 = port.parse().unwrap();
            assert!((1024..65535).contains(&port_num));
        }
    }

    #[test]
    fn generate_username_is_lowercase() {
        let username = generate_username();
        assert_eq!(username, username.to_ascii_lowercase());
        assert!(!username.is_empty());
    }

    #[test]
    fn generate_email_is_lowercase() {
        let email = generate_email();
        assert_eq!(email, email.to_ascii_lowercase());
        assert!(email.contains('@'));
    }

    #[test]
    fn generate_jwt_with_length_returns_hex() {
        let result = generate_jwt(GenerateJwtOptions {
            length: Some(16),
            ..Default::default()
        });
        assert_eq!(result.token.len(), 32); // 16 bytes = 32 hex chars
        assert!(result.token.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn generate_jwt_with_secret_produces_valid_jwt() {
        let result = generate_jwt(GenerateJwtOptions {
            secret: Some("test-secret".to_string()),
            ..Default::default()
        });
        assert_eq!(result.token.split('.').count(), 3); // header.payload.signature
        assert!(!result.token.is_empty());
    }

    #[test]
    fn generate_jwt_with_custom_payload() {
        let result = generate_jwt(GenerateJwtOptions {
            secret: Some("secret".to_string()),
            payload: Some(serde_json::json!({"sub": "user123"})),
            ..Default::default()
        });
        assert!(!result.token.is_empty());
        assert_eq!(result.token.split('.').count(), 3);
    }

    #[test]
    fn process_value_resolves_domain_placeholder() {
        let schema = test_schema();
        let vars = HashMap::new();
        let result = process_value("https://${domain}", &vars, &schema);
        assert!(result.starts_with("https://"));
        assert!(result.ends_with(".sslip.io"));
    }

    #[test]
    fn process_value_resolves_hash_placeholder() {
        let schema = test_schema();
        let vars = HashMap::new();
        let result = process_value("key-${hash}", &vars, &schema);
        assert!(result.starts_with("key-"));
        assert_eq!(result.len(), 12); // "key-" + 8 hex chars
    }

    #[test]
    fn process_value_resolves_hash_with_length() {
        let schema = test_schema();
        let vars = HashMap::new();
        let template = "key-$".to_owned() + "{hash:16}";
        let result = process_value(&template, &vars, &schema);
        let _ = &result;
        assert!(result.starts_with("key-"));
        assert_eq!(result.len(), 20); // "key-" (4) + 16 hex chars
    }

    #[test]
    fn process_value_resolves_uuid_placeholder() {
        let schema = test_schema();
        let vars = HashMap::new();
        let result = process_value("id-${uuid}", &vars, &schema);
        assert!(result.starts_with("id-"));
        assert_eq!(result.len(), 39); // "id-" + 36 uuid chars
    }

    #[test]
    fn process_value_resolves_variable_reference() {
        let schema = test_schema();
        let mut vars = HashMap::new();
        vars.insert("myvar".to_string(), "hello".to_string());
        let result = process_value("prefix-${myvar}-suffix", &vars, &schema);
        assert_eq!(result, "prefix-hello-suffix");
    }

    #[test]
    fn process_value_leaves_unknown_placeholder() {
        let schema = test_schema();
        let vars = HashMap::new();
        let result = process_value("val-${unknown}", &vars, &schema);
        assert_eq!(result, "val-${unknown}");
    }

    #[test]
    fn process_value_resolves_base64() {
        let schema = test_schema();
        let vars = HashMap::new();
        let template = "data-$".to_owned() + "{base64:16}";
        let result = process_value(&template, &vars, &schema);
        assert!(result.starts_with("data-"));
    }

    #[test]
    fn process_value_resolves_password() {
        let schema = test_schema();
        let vars = HashMap::new();
        let result = process_value("pw-${password:12}", &vars, &schema);
        assert!(result.starts_with("pw-"));
    }

    #[test]
    fn process_value_resolves_random_port() {
        let schema = test_schema();
        let vars = HashMap::new();
        let result = process_value("port-${randomPort}", &vars, &schema);
        assert!(result.starts_with("port-"));
        let port_str = &result[5..];
        let port: u16 = port_str.parse().unwrap();
        assert!((1024..65535).contains(&port));
    }

    #[test]
    fn process_value_no_placeholders_returns_original() {
        let schema = test_schema();
        let vars = HashMap::new();
        let result = process_value("plain text", &vars, &schema);
        assert_eq!(result, "plain text");
    }

    #[test]
    fn process_value_multiple_placeholders() {
        let schema = test_schema();
        let mut vars = HashMap::new();
        vars.insert("name".to_string(), "app".to_string());
        let template = "$".to_owned() + "{name}-$" + "{hash:4}";
        let result = process_value(&template, &vars, &schema);
        assert!(result.starts_with("app-"));
        assert_eq!(result.len(), 8); // "app-" + 4 hex chars (hash:4 = 4 chars)
    }
}
