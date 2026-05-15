//! Template processing: variable substitution, domain/env/mount resolution.
//!
//! Maps to: dokploy/packages/server/src/templates/processors.ts
//! Takes a [`CompleteTemplate`] and a [`Schema`], resolves all `${...}`
//! placeholders, and returns a [`ProcessedTemplate`] with final envs,
//! domains, and mounts.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::helpers::{generate_random_domain, process_value, Schema};

/// A single domain configuration from a template.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DomainConfig {
    /// The Docker service name this domain maps to.
    pub service_name: String,
    /// The container port to route to.
    pub port: u16,
    /// Optional URL path prefix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Host / domain name. If `None`, a random domain is generated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

/// A single mount (file) configuration from a template.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MountConfig {
    /// Destination file path inside the container.
    pub file_path: String,
    /// File content (may contain `${...}` placeholders).
    pub content: String,
}

/// Template configuration section.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TemplateConfig {
    /// Whether the deployment is isolated (default: true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolated: Option<bool>,
    /// Domain configurations.
    #[serde(default)]
    pub domains: Vec<DomainConfig>,
    /// Environment variables, either as a map or as an array of strings.
    #[serde(default)]
    pub env: TemplateEnv,
    /// File mount configurations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mounts: Option<Vec<MountConfig>>,
}

/// Template environment variables: either an object map or an array.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TemplateEnv {
    /// Object form: `{ "KEY": "value" }`.
    Object(HashMap<String, serde_json::Value>),
    /// Array form: `["KEY=value", ...]`.
    Array(Vec<TemplateEnvItem>),
}

/// A single item in the array-form environment.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TemplateEnvItem {
    /// A raw string like `"KEY=value"`.
    String(String),
    /// A key-value pair.
    Object(HashMap<String, serde_json::Value>),
}

impl Default for TemplateEnv {
    fn default() -> Self {
        Self::Object(HashMap::new())
    }
}

/// Complete template definition, including metadata and configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompleteTemplate {
    /// Template metadata.
    #[serde(default)]
    pub metadata: serde_json::Value,
    /// Template variables (may reference `${...}` helpers).
    #[serde(default)]
    pub variables: HashMap<String, String>,
    /// Template configuration.
    #[serde(default)]
    pub config: TemplateConfig,
}

/// The output of template processing.
#[derive(Debug, Clone)]
pub struct ProcessedTemplate {
    /// Resolved domain configurations.
    pub domains: Vec<DomainConfig>,
    /// Resolved environment variable strings (`KEY=value`).
    pub envs: Vec<String>,
    /// Resolved mount configurations.
    pub mounts: Vec<MountConfig>,
}

/// Process variables in a template.
///
/// First pass: resolve standalone helper calls (e.g. `${domain}`, `${base64:32}`).
/// Second pass: resolve references to other already-resolved variables.
fn process_variables(template: &CompleteTemplate, schema: &Schema) -> HashMap<String, String> {
    let mut variables = HashMap::new();

    // First pass: resolve variables whose values are pure helper calls
    for (key, value) in &template.variables {
        let val = resolve_first_pass_variable(value, schema);
        variables.insert(key.clone(), val);
    }

    // Second pass: resolve any remaining ${var} references within variable values
    let empty_map = HashMap::new();
    for key in template.variables.keys() {
        if let Some(val) = variables.get_mut(key) {
            *val = process_value(val, &empty_map, schema);
        }
    }

    variables
}

/// Resolve a variable value in the first pass.
fn resolve_first_pass_variable(value: &str, schema: &Schema) -> String {
    if value == "${domain}" {
        return generate_random_domain(schema);
    }
    if let Some(rest) = value.strip_prefix("${base64:") {
        if let Some(len_str) = rest.strip_suffix('}') {
            let length = len_str.parse::<usize>().unwrap_or(32);
            return crate::helpers::generate_base64(length);
        }
    }
    if let Some(rest) = value.strip_prefix("${password:") {
        if let Some(len_str) = rest.strip_suffix('}') {
            let length = len_str.parse::<usize>().unwrap_or(16);
            return crate::helpers::generate_password(length);
        }
    }
    if value == "${hash}" {
        return crate::helpers::generate_hash(8);
    }
    if let Some(rest) = value.strip_prefix("${hash:") {
        if let Some(len_str) = rest.strip_suffix('}') {
            let length = len_str.parse::<usize>().unwrap_or(8);
            return crate::helpers::generate_hash(length);
        }
    }
    value.to_owned()
}

/// Process domains from a template.
fn process_domains(
    template: &CompleteTemplate,
    variables: &HashMap<String, String>,
    schema: &Schema,
) -> Vec<DomainConfig> {
    let domains = &template.config.domains;
    if domains.is_empty() || domains.iter().all(|d| d.service_name.is_empty()) {
        return Vec::new();
    }

    domains
        .iter()
        .map(|domain| {
            let host = domain
                .host
                .as_deref()
                .map(|h| process_value(h, variables, schema))
                .unwrap_or_else(|| generate_random_domain(schema));
            DomainConfig {
                service_name: domain.service_name.clone(),
                port: domain.port,
                path: domain.path.clone(),
                host: Some(host),
            }
        })
        .collect()
}

/// Process environment variables from a template.
fn process_env_vars(
    template: &CompleteTemplate,
    variables: &HashMap<String, String>,
    schema: &Schema,
) -> Vec<String> {
    match &template.config.env {
        TemplateEnv::Object(map) if map.is_empty() => Vec::new(),
        TemplateEnv::Object(map) => map
            .iter()
            .map(|(key, value)| {
                let processed = match value {
                    serde_json::Value::String(s) => process_value(s, variables, schema),
                    other => other.to_string(),
                };
                format!("{key}={processed}")
            })
            .collect(),
        TemplateEnv::Array(arr) if arr.is_empty() => Vec::new(),
        TemplateEnv::Array(arr) => arr
            .iter()
            .map(|item| match item {
                TemplateEnvItem::String(s) => process_value(s, variables, schema),
                TemplateEnvItem::Object(obj) => {
                    if let Some((key, value)) = obj.iter().next() {
                        let processed = match value {
                            serde_json::Value::String(s) => {
                                process_value(s, variables, schema)
                            }
                            other => other.to_string(),
                        };
                        format!("{key}={processed}")
                    } else {
                        String::new()
                    }
                }
            })
            .collect(),
    }
}

/// Process mounts from a template.
fn process_mounts(
    template: &CompleteTemplate,
    variables: &HashMap<String, String>,
    schema: &Schema,
) -> Vec<MountConfig> {
    let mounts = match &template.config.mounts {
        Some(m) if !m.is_empty() => m,
        _ => return Vec::new(),
    };

    mounts
        .iter()
        .filter(|m| !m.file_path.is_empty() || !m.content.is_empty())
        .map(|mount| MountConfig {
            file_path: process_value(&mount.file_path, variables, schema),
            content: process_value(&mount.content, variables, schema),
        })
        .collect()
}

/// Process a complete template: resolve all variables, domains, envs, mounts.
pub fn process_template(template: &CompleteTemplate, schema: &Schema) -> ProcessedTemplate {
    let variables = process_variables(template, schema);

    ProcessedTemplate {
        domains: process_domains(template, &variables, schema),
        envs: process_env_vars(template, &variables, schema),
        mounts: process_mounts(template, &variables, schema),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::helpers::Schema;

    fn test_schema() -> Schema {
        Schema {
            server_ip: "10.0.0.1".to_string(),
            project_name: "test-project".to_string(),
        }
    }

    #[test]
    fn process_template_with_empty_config() {
        let template = CompleteTemplate {
            metadata: serde_json::json!({}),
            variables: HashMap::new(),
            config: TemplateConfig::default(),
        };
        let result = process_template(&template, &test_schema());
        assert!(result.domains.is_empty());
        assert!(result.envs.is_empty());
        assert!(result.mounts.is_empty());
    }

    #[test]
    fn process_template_with_domains() {
        let template = CompleteTemplate {
            metadata: serde_json::json!({}),
            variables: HashMap::new(),
            config: TemplateConfig {
                isolated: None,
                domains: vec![DomainConfig {
                    service_name: "web".to_string(),
                    port: 3000,
                    path: None,
                    host: None,
                }],
                env: TemplateEnv::default(),
                mounts: None,
            },
        };
        let result = process_template(&template, &test_schema());
        assert_eq!(result.domains.len(), 1);
        assert_eq!(result.domains[0].service_name, "web");
        assert_eq!(result.domains[0].port, 3000);
        assert!(result.domains[0].host.is_some());
        assert!(result.domains[0].host.as_ref().unwrap().ends_with(".sslip.io"));
    }

    #[test]
    fn process_template_with_explicit_host() {
        let template = CompleteTemplate {
            metadata: serde_json::json!({}),
            variables: HashMap::new(),
            config: TemplateConfig {
                isolated: None,
                domains: vec![DomainConfig {
                    service_name: "api".to_string(),
                    port: 8080,
                    path: Some("/api".to_string()),
                    host: Some("myapp.example.com".to_string()),
                }],
                env: TemplateEnv::default(),
                mounts: None,
            },
        };
        let result = process_template(&template, &test_schema());
        assert_eq!(result.domains[0].host.as_deref(), Some("myapp.example.com"));
        assert_eq!(result.domains[0].path.as_deref(), Some("/api"));
    }

    #[test]
    fn process_template_with_env_object() {
        let mut env_map = HashMap::new();
        env_map.insert("DATABASE_URL".to_string(), serde_json::json!("postgres://db"));
        env_map.insert("PORT".to_string(), serde_json::json!("3000"));

        let template = CompleteTemplate {
            metadata: serde_json::json!({}),
            variables: HashMap::new(),
            config: TemplateConfig {
                isolated: None,
                domains: vec![],
                env: TemplateEnv::Object(env_map),
                mounts: None,
            },
        };
        let result = process_template(&template, &test_schema());
        assert_eq!(result.envs.len(), 2);
        assert!(result.envs.iter().any(|e| e.starts_with("DATABASE_URL=")));
        assert!(result.envs.iter().any(|e| e.starts_with("PORT=")));
    }

    #[test]
    fn process_template_with_env_array_strings() {
        let template = CompleteTemplate {
            metadata: serde_json::json!({}),
            variables: HashMap::new(),
            config: TemplateConfig {
                isolated: None,
                domains: vec![],
                env: TemplateEnv::Array(vec![
                    TemplateEnvItem::String("KEY=value".to_string()),
                    TemplateEnvItem::String("OTHER=thing".to_string()),
                ]),
                mounts: None,
            },
        };
        let result = process_template(&template, &test_schema());
        assert_eq!(result.envs.len(), 2);
        assert!(result.envs.contains(&"KEY=value".to_string()));
        assert!(result.envs.contains(&"OTHER=thing".to_string()));
    }

    #[test]
    fn process_template_with_env_array_objects() {
        let mut obj = HashMap::new();
        obj.insert("APP_KEY".to_string(), serde_json::json!("secret123"));

        let template = CompleteTemplate {
            metadata: serde_json::json!({}),
            variables: HashMap::new(),
            config: TemplateConfig {
                isolated: None,
                domains: vec![],
                env: TemplateEnv::Array(vec![TemplateEnvItem::Object(obj)]),
                mounts: None,
            },
        };
        let result = process_template(&template, &test_schema());
        assert_eq!(result.envs.len(), 1);
        assert_eq!(result.envs[0], "APP_KEY=secret123");
    }

    #[test]
    fn process_template_with_mounts() {
        let template = CompleteTemplate {
            metadata: serde_json::json!({}),
            variables: HashMap::new(),
            config: TemplateConfig {
                isolated: None,
                domains: vec![],
                env: TemplateEnv::default(),
                mounts: Some(vec![MountConfig {
                    file_path: "/etc/app/config.yml".to_string(),
                    content: "key: ${hash}".to_string(),
                }]),
            },
        };
        let result = process_template(&template, &test_schema());
        assert_eq!(result.mounts.len(), 1);
        assert_eq!(result.mounts[0].file_path, "/etc/app/config.yml");
        assert!(result.mounts[0].content.starts_with("key: "));
    }

    #[test]
    fn process_template_with_variable_references() {
        let mut variables = HashMap::new();
        variables.insert("APP_NAME".to_string(), "myapp".to_string());
        variables.insert("DB_PASS".to_string(), "${password:16}".to_string());

        let mut env_map = HashMap::new();
        env_map.insert("APP".to_string(), serde_json::json!("${APP_NAME}"));

        let template = CompleteTemplate {
            metadata: serde_json::json!({}),
            variables,
            config: TemplateConfig {
                isolated: None,
                domains: vec![],
                env: TemplateEnv::Object(env_map),
                mounts: None,
            },
        };
        let result = process_template(&template, &test_schema());
        assert!(result.envs[0].contains("myapp"));
    }

    #[test]
    fn process_template_empty_domains_skipped() {
        let template = CompleteTemplate {
            metadata: serde_json::json!({}),
            variables: HashMap::new(),
            config: TemplateConfig {
                isolated: None,
                domains: vec![DomainConfig {
                    service_name: String::new(),
                    port: 0,
                    path: None,
                    host: None,
                }],
                env: TemplateEnv::default(),
                mounts: None,
            },
        };
        let result = process_template(&template, &test_schema());
        assert!(result.domains.is_empty());
    }

    #[test]
    fn process_template_empty_mounts_skipped() {
        let template = CompleteTemplate {
            metadata: serde_json::json!({}),
            variables: HashMap::new(),
            config: TemplateConfig {
                isolated: None,
                domains: vec![],
                env: TemplateEnv::default(),
                mounts: Some(vec![]),
            },
        };
        let result = process_template(&template, &test_schema());
        assert!(result.mounts.is_empty());
    }

    #[test]
    fn template_env_default_is_empty_object() {
        let env = TemplateEnv::default();
        match env {
            TemplateEnv::Object(map) => assert!(map.is_empty()),
            TemplateEnv::Array(_) => unreachable!("default should be Object"),
        }
    }

    #[test]
    fn domain_config_serialization_roundtrip() {
        let dc = DomainConfig {
            service_name: "web".to_string(),
            port: 8080,
            path: Some("/api".to_string()),
            host: Some("example.com".to_string()),
        };
        let json = serde_json::to_string(&dc).unwrap();
        let parsed: DomainConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.service_name, "web");
        assert_eq!(parsed.port, 8080);
    }

    #[test]
    fn mount_config_serialization_roundtrip() {
        let mc = MountConfig {
            file_path: "/etc/config".to_string(),
            content: "hello".to_string(),
        };
        let json = serde_json::to_string(&mc).unwrap();
        let parsed: MountConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.file_path, "/etc/config");
        assert_eq!(parsed.content, "hello");
    }

    #[test]
    fn complete_template_deserialization() {
        let json = r#"{
            "metadata": {"name": "test"},
            "variables": {"PORT": "3000"},
            "config": {
                "domains": [],
                "env": {"KEY": "val"},
                "mounts": []
            }
        }"#;
        let template: CompleteTemplate = serde_json::from_str(json).unwrap();
        assert_eq!(template.variables.get("PORT").unwrap(), "3000");
    }
}
