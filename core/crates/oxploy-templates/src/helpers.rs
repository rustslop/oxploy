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
