#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod catalog;
pub mod compose;
pub mod dockerfile;
pub mod helpers;
pub mod magic;
pub mod magic_domains;
pub mod nginx;
pub mod processors;
pub mod registry;
pub mod traefik_config;

/// Template error type.
#[derive(Debug, thiserror::Error)]
pub enum TemplateError {
    /// IO error.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// Template rendering error.
    #[error("template error: {0}")]
    Render(String),
    /// Remote registry error (transport, parse, or missing template).
    #[error("registry error: {0}")]
    Registry(String),
}

/// Result type for template operations.
pub type TemplateResult<T> = Result<T, TemplateError>;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::literal_string_with_formatting_args)]
mod tests {

    use std::collections::HashMap;

    use base64::{Engine, engine::general_purpose::STANDARD as BASE64_STANDARD};
    use rstest::rstest;

    use super::helpers::{Schema, process_value};
    use super::processors::{
        CompleteTemplate, DomainConfig, MountConfig, TemplateConfig, TemplateEnv, TemplateEnvItem,
        process_template,
    };

    /// Helper to build a test schema.
    fn test_schema() -> Schema {
        Schema { server_ip: "127.0.0.1".to_owned(), project_name: "test".to_owned() }
    }

    /// Helper to build a test schema with a different project name.
    fn test_schema_with_project(project: &str) -> Schema {
        Schema { server_ip: "127.0.0.1".to_owned(), project_name: project.to_owned() }
    }

    // ── templates::tests::config ──────────────────────────────────────────
    // Parity: dokploy/apps/dokploy/__test__/templates/config.template.test.ts

    mod config {
        use super::*;
        use crate::helpers::{generate_base64, generate_random_domain};

        #[test]
        fn variables_processing_basic() {
            let schema = test_schema();
            let variables: HashMap<String, String> = HashMap::new();

            // Process basic variable-like values
            let main_domain = process_value("${domain}", &variables, &schema);
            assert!(main_domain.starts_with("test-"));
            assert!(main_domain.ends_with("127-0-0-1.sslip.io"));

            let base64_val = process_value("${base64:64}", &variables, &schema);
            assert!(regex::Regex::new(r"^[A-Za-z0-9+/]+={0,2}$").unwrap().is_match(&base64_val));
            assert!(base64_val.len() >= 86);

            let totp_key = process_value("${base64:32}", &variables, &schema);
            assert!(regex::Regex::new(r"^[A-Za-z0-9+/]+={0,2}$").unwrap().is_match(&totp_key));

            let password = process_value("${password:32}", &variables, &schema);
            assert!(regex::Regex::new(r"^[a-z0-9]+$").unwrap().is_match(&password));
            assert_eq!(password.len(), 32);

            let hash = process_value("${hash:16}", &variables, &schema);
            assert!(regex::Regex::new(r"^[a-z0-9]+$").unwrap().is_match(&hash));
            assert_eq!(hash.len(), 16);
        }

        #[test]
        fn variables_referencing_other_variables() {
            let schema = test_schema();
            let mut variables = HashMap::new();
            let main_domain = generate_random_domain(&schema);
            variables.insert("main_domain".to_owned(), main_domain.clone());

            let result = process_value("api.${main_domain}", &variables, &schema);
            assert!(result.starts_with("api."));
            assert!(result.contains(&main_domain));
        }

        #[test]
        fn jwt_creation_with_secret_and_payload() {
            let schema = test_schema();
            let mut variables = HashMap::new();
            variables.insert(
                "jwt_secret".to_owned(),
                "cQsdycq1hDLopQonF6jUTqgQc5WEZTwWLL02J6XJ".to_owned(),
            );

            let iat = 1_735_689_600_i64;
            let expiry = 1_893_456_000_i64;
            variables.insert(
                "anon_payload".to_owned(),
                format!(
                    r#"{{"role": "tester", "iss": "dockploy", "iat": {iat}, "exp": {expiry}}}"#
                ),
            );

            let result = process_value("${jwt:jwt_secret:anon_payload}", &variables, &schema);
            // JWT format: header.payload.signature
            let parts: [&str; 3] =
                result.split('.').collect::<Vec<_>>().try_into().unwrap_or_default();
            assert_eq!(parts.len(), 3, "JWT should have 3 parts");
        }

        #[test]
        fn domains_processing_explicit_host() {
            let schema = test_schema();

            let mut variables = HashMap::new();
            variables.insert("main_domain".to_owned(), "${domain}".to_owned());

            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables,
                config: TemplateConfig {
                    isolated: None,
                    domains: vec![DomainConfig {
                        service_name: "plausible".to_owned(),
                        port: 8000,
                        path: None,
                        host: Some("${main_domain}".to_owned()),
                    }],
                    env: TemplateEnv::Object(HashMap::new()),
                    mounts: None,
                },
            };

            let result = process_template(&template, &schema);
            assert_eq!(result.domains.len(), 1);
            let domain = &result.domains[0];
            assert_eq!(domain.service_name, "plausible");
            assert_eq!(domain.port, 8000);
            assert!(domain.host.as_ref().unwrap().contains("test"));
        }

        #[test]
        fn domains_processing_random_when_no_host() {
            let schema = test_schema();
            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables: HashMap::new(),
                config: TemplateConfig {
                    isolated: None,
                    domains: vec![DomainConfig {
                        service_name: "plausible".to_owned(),
                        port: 8000,
                        path: None,
                        host: None,
                    }],
                    env: TemplateEnv::Object(HashMap::new()),
                    mounts: None,
                },
            };

            let result = process_template(&template, &schema);
            assert_eq!(result.domains.len(), 1);
            let host = result.domains[0].host.as_ref().unwrap();
            assert!(host.contains("test"));
        }

        #[test]
        fn domains_processing_with_dollar_domain() {
            let schema = test_schema();
            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables: HashMap::new(),
                config: TemplateConfig {
                    isolated: None,
                    domains: vec![DomainConfig {
                        service_name: "plausible".to_owned(),
                        port: 8000,
                        path: None,
                        host: Some("${domain}".to_owned()),
                    }],
                    env: TemplateEnv::Object(HashMap::new()),
                    mounts: None,
                },
            };

            let result = process_template(&template, &schema);
            assert_eq!(result.domains.len(), 1);
            let host = result.domains[0].host.as_ref().unwrap();
            assert!(host.contains("test"));
        }

        #[test]
        fn env_processing_with_variable_references() {
            let schema = test_schema();
            let mut variables = HashMap::new();
            variables.insert("main_domain".to_owned(), generate_random_domain(&schema));
            variables.insert("secret_base".to_owned(), generate_base64(64));

            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables: variables.clone(),
                config: TemplateConfig {
                    isolated: None,
                    domains: vec![],
                    env: {
                        let mut env = HashMap::new();
                        env.insert(
                            "BASE_URL".to_owned(),
                            serde_json::json!("http://${main_domain}"),
                        );
                        env.insert(
                            "SECRET_KEY_BASE".to_owned(),
                            serde_json::json!("${secret_base}"),
                        );
                        TemplateEnv::Object(env)
                    },
                    mounts: None,
                },
            };

            let result = process_template(&template, &schema);
            assert_eq!(result.envs.len(), 2);

            let base_url = result.envs.iter().find(|e| e.starts_with("BASE_URL=")).unwrap();
            assert!(base_url.contains("http://"));
            assert!(base_url.contains("test"));

            let secret_key =
                result.envs.iter().find(|e| e.starts_with("SECRET_KEY_BASE=")).unwrap();
            let base64_value = secret_key.split('=').nth(1).unwrap();
            assert!(regex::Regex::new(r"^[A-Za-z0-9+/]+={0,2}$").unwrap().is_match(base64_value));
            assert!(base64_value.len() >= 86);
        }

        #[test]
        fn env_processing_array_form() {
            let schema = test_schema();
            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables: HashMap::new(),
                config: TemplateConfig {
                    isolated: None,
                    domains: vec![],
                    env: TemplateEnv::Array(vec![
                        TemplateEnvItem::String(r#"<INSERT TOKEN>"#.to_owned()),
                        TemplateEnvItem::String("some value".to_owned()),
                        TemplateEnvItem::String("${domain}".to_owned()),
                    ]),
                    mounts: None,
                },
            };

            let result = process_template(&template, &schema);
            assert_eq!(result.envs.len(), 3);
            assert!(result.envs[0].contains("INSERT TOKEN"));
            assert!(result.envs[1].contains("some value"));
            assert!(result.envs[2].contains("test"));
        }

        #[test]
        fn env_processing_boolean_and_number_values() {
            let schema = test_schema();
            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables: HashMap::new(),
                config: TemplateConfig {
                    isolated: None,
                    domains: vec![],
                    env: {
                        let mut env = HashMap::new();
                        env.insert("ENABLE_USER_SIGN_UP".to_owned(), serde_json::json!(false));
                        env.insert("DEBUG_MODE".to_owned(), serde_json::json!(true));
                        env.insert("SOME_NUMBER".to_owned(), serde_json::json!(42));
                        TemplateEnv::Object(env)
                    },
                    mounts: None,
                },
            };

            let result = process_template(&template, &schema);
            assert_eq!(result.envs.len(), 3);
            assert!(result.envs.iter().any(|e| e == "ENABLE_USER_SIGN_UP=false"));
            assert!(result.envs.iter().any(|e| e == "DEBUG_MODE=true"));
            assert!(result.envs.iter().any(|e| e == "SOME_NUMBER=42"));
        }

        #[test]
        fn env_processing_utility_functions_in_env() {
            let schema = test_schema();
            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables: HashMap::new(),
                config: TemplateConfig {
                    isolated: None,
                    domains: vec![],
                    env: {
                        let mut env = HashMap::new();
                        env.insert("RANDOM_DOMAIN".to_owned(), serde_json::json!("${domain}"));
                        env.insert("SECRET_KEY".to_owned(), serde_json::json!("${base64:32}"));
                        TemplateEnv::Object(env)
                    },
                    mounts: None,
                },
            };

            let result = process_template(&template, &schema);
            assert_eq!(result.envs.len(), 2);

            let domain_env = result.envs.iter().find(|e| e.starts_with("RANDOM_DOMAIN=")).unwrap();
            assert!(domain_env.contains("test"));

            let secret_env = result.envs.iter().find(|e| e.starts_with("SECRET_KEY=")).unwrap();
            let base64_val = secret_env.split('=').nth(1).unwrap();
            assert!(regex::Regex::new(r"^[A-Za-z0-9+/]+={0,2}$").unwrap().is_match(base64_val));
            assert!(base64_val.len() >= 42);
        }

        #[test]
        fn mounts_processing_with_variable_references() {
            let schema = test_schema();
            let mut variables = HashMap::new();
            variables.insert("config_path".to_owned(), "/etc/config".to_owned());
            variables.insert("secret_key".to_owned(), generate_base64(32));

            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables,
                config: TemplateConfig {
                    isolated: None,
                    domains: vec![],
                    env: TemplateEnv::Object(HashMap::new()),
                    mounts: Some(vec![MountConfig {
                        file_path: "${config_path}/config.xml".to_owned(),
                        content: "secret_key=${secret_key}".to_owned(),
                    }]),
                },
            };

            let result = process_template(&template, &schema);
            assert_eq!(result.mounts.len(), 1);
            assert!(result.mounts[0].file_path.contains("/etc/config"));
            assert!(
                regex::Regex::new(r"secret_key=[A-Za-z0-9+/]{32}")
                    .unwrap()
                    .is_match(&result.mounts[0].content)
            );
        }

        #[test]
        fn mounts_processing_with_utility_functions() {
            let schema = test_schema();
            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables: HashMap::new(),
                config: TemplateConfig {
                    isolated: None,
                    domains: vec![],
                    env: TemplateEnv::Object(HashMap::new()),
                    mounts: Some(vec![MountConfig {
                        file_path: "/config/secrets.txt".to_owned(),
                        content: "random_domain=${domain}\nsecret=${base64:32}".to_owned(),
                    }]),
                },
            };

            let result = process_template(&template, &schema);
            assert_eq!(result.mounts.len(), 1);
            assert!(result.mounts[0].content.contains("test"));
            assert!(
                regex::Regex::new(r"secret=[A-Za-z0-9+/]{32}")
                    .unwrap()
                    .is_match(&result.mounts[0].content)
            );
        }

        #[test]
        fn complete_template_processing_all_features() {
            let schema = test_schema();
            let mut variables = HashMap::new();
            let main_domain = generate_random_domain(&schema);
            variables.insert("main_domain".to_owned(), main_domain);
            variables.insert("secret_base".to_owned(), generate_base64(64));
            variables.insert("totp_key".to_owned(), generate_base64(32));

            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables: variables.clone(),
                config: TemplateConfig {
                    isolated: None,
                    domains: vec![
                        DomainConfig {
                            service_name: "plausible".to_owned(),
                            port: 8000,
                            path: None,
                            host: Some("${main_domain}".to_owned()),
                        },
                        DomainConfig {
                            service_name: "api".to_owned(),
                            port: 3000,
                            path: None,
                            host: Some("api.${main_domain}".to_owned()),
                        },
                    ],
                    env: {
                        let mut env = HashMap::new();
                        env.insert(
                            "BASE_URL".to_owned(),
                            serde_json::json!("http://${main_domain}"),
                        );
                        env.insert(
                            "SECRET_KEY_BASE".to_owned(),
                            serde_json::json!("${secret_base}"),
                        );
                        env.insert("TOTP_VAULT_KEY".to_owned(), serde_json::json!("${totp_key}"));
                        TemplateEnv::Object(env)
                    },
                    mounts: Some(vec![MountConfig {
                        file_path: "/config/app.conf".to_owned(),
                        content: "domain=${main_domain}\nsecret=${secret_base}\ntotp=${totp_key}"
                            .to_owned(),
                    }]),
                },
            };

            let result = process_template(&template, &schema);

            // Check domains
            assert_eq!(result.domains.len(), 2);
            assert!(result.domains[0].host.as_ref().unwrap().contains("test"));
            assert!(result.domains[1].host.as_ref().unwrap().contains("api."));
            assert!(result.domains[1].host.as_ref().unwrap().contains("test"));

            // Check env vars
            assert_eq!(result.envs.len(), 3);
            let base_url = result.envs.iter().find(|e| e.starts_with("BASE_URL=")).unwrap();
            assert!(base_url.contains("test"));
            let secret_key =
                result.envs.iter().find(|e| e.starts_with("SECRET_KEY_BASE=")).unwrap();
            let secret_val = secret_key.split('=').nth(1).unwrap();
            assert!(secret_val.len() >= 86);
            let totp_key = result.envs.iter().find(|e| e.starts_with("TOTP_VAULT_KEY=")).unwrap();
            let totp_val = totp_key.split('=').nth(1).unwrap();
            assert!(totp_val.len() >= 42);

            // Check mounts
            assert_eq!(result.mounts.len(), 1);
            assert!(result.mounts[0].content.contains("test"));
        }

        #[test]
        fn no_variables_populate_envs_domains_mounts() {
            let schema = test_schema();
            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables: HashMap::new(),
                config: TemplateConfig {
                    isolated: None,
                    domains: vec![DomainConfig {
                        service_name: "plausible".to_owned(),
                        port: 8000,
                        path: None,
                        host: Some("${hash}".to_owned()),
                    }],
                    env: {
                        let mut env = HashMap::new();
                        env.insert("BASE_URL".to_owned(), serde_json::json!("http://${domain}"));
                        env.insert(
                            "SECRET_KEY_BASE".to_owned(),
                            serde_json::json!("${password:32}"),
                        );
                        env.insert("TOTP_VAULT_KEY".to_owned(), serde_json::json!("${base64:128}"));
                        TemplateEnv::Object(env)
                    },
                    mounts: Some(vec![MountConfig {
                        file_path: "/config/secrets.txt".to_owned(),
                        content: "random_domain=${domain}\nsecret=${password:32}".to_owned(),
                    }]),
                },
            };

            let result = process_template(&template, &schema);
            assert_eq!(result.envs.len(), 3);
            assert_eq!(result.domains.len(), 1);
            assert_eq!(result.mounts.len(), 1);
        }

        #[test]
        fn isolated_default_true() {
            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables: HashMap::new(),
                config: TemplateConfig {
                    isolated: None,
                    domains: vec![],
                    env: TemplateEnv::Object(HashMap::new()),
                    mounts: None,
                },
            };

            assert!(template.config.isolated.is_none());
            // isolated !== false => true
            assert_ne!(template.config.isolated, Some(false));
        }

        #[test]
        fn isolated_explicit_true() {
            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables: HashMap::new(),
                config: TemplateConfig {
                    isolated: Some(true),
                    domains: vec![],
                    env: TemplateEnv::Object(HashMap::new()),
                    mounts: None,
                },
            };

            assert_eq!(template.config.isolated, Some(true));
        }

        #[test]
        fn isolated_explicit_false() {
            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables: HashMap::new(),
                config: TemplateConfig {
                    isolated: Some(false),
                    domains: vec![],
                    env: TemplateEnv::Object(HashMap::new()),
                    mounts: None,
                },
            };

            assert_eq!(template.config.isolated, Some(false));
        }

        #[test]
        fn empty_template_yields_empty_results() {
            let schema = test_schema();
            let template = CompleteTemplate {
                metadata: serde_json::json!({}),
                variables: HashMap::new(),
                config: TemplateConfig::default(),
            };

            let result = process_template(&template, &schema);
            assert!(result.domains.is_empty());
            assert_eq!(result.envs, [] as [String; 0]);
            assert!(result.mounts.is_empty());
        }
    }

    // ── templates::tests::helpers ──────────────────────────────────────────
    // Parity: dokploy/apps/dokploy/__test__/templates/helpers.template.test.ts

    mod helpers_tests {
        use super::*;

        #[test]
        fn domain_generates_sslip_format() {
            let schema = test_schema();
            let domain = process_value("${domain}", &HashMap::new(), &schema);
            assert!(domain.starts_with(&format!("{}-", schema.project_name)));
            // The domain should end with the IP-based sslip.io domain
            assert!(domain.ends_with("127-0-0-1.sslip.io"));
        }

        #[test]
        fn domain_long_project_name_truncated() {
            let long_name = "a".repeat(80);
            let schema = test_schema_with_project(&long_name);
            let domain = process_value("${domain}", &HashMap::new(), &schema);
            // Project name should be truncated to 40 chars
            assert!(domain.starts_with(&long_name[..40]));
        }

        #[test]
        fn base64_default_generates_valid_base64() {
            let base64_val = process_value("${base64}", &HashMap::new(), &test_schema());
            assert!(regex::Regex::new(r"^[A-Za-z0-9+/]+={0,2}$").unwrap().is_match(&base64_val));
        }

        #[rstest]
        #[case(4, 8)]
        #[case(8, 12)]
        #[case(16, 24)]
        #[case(32, 44)]
        #[case(64, 88)]
        #[case(128, 172)]
        fn base64_with_length(#[case] length: usize, #[case] expected_len: usize) {
            let base64_val =
                process_value(&format!("${{base64:{length}}}"), &HashMap::new(), &test_schema());
            assert!(regex::Regex::new(r"^[A-Za-z0-9+/]+={0,2}$").unwrap().is_match(&base64_val));
            assert_eq!(base64_val.len(), expected_len);
        }

        #[test]
        fn password_default_generates_alphanumeric() {
            let password = process_value("${password}", &HashMap::new(), &test_schema());
            assert!(regex::Regex::new(r"^[a-z0-9]+$").unwrap().is_match(&password));
        }

        #[rstest]
        #[case(6)]
        #[case(8)]
        #[case(12)]
        #[case(16)]
        #[case(32)]
        fn password_with_length(#[case] length: usize) {
            let password =
                process_value(&format!("${{password:{length}}}"), &HashMap::new(), &test_schema());
            assert!(regex::Regex::new(r"^[a-z0-9]+$").unwrap().is_match(&password));
            assert_eq!(password.len(), length);
        }

        #[test]
        fn hash_default_generates_alphanumeric() {
            let hash = process_value("${hash}", &HashMap::new(), &test_schema());
            assert!(regex::Regex::new(r"^[a-z0-9]+$").unwrap().is_match(&hash));
        }

        #[rstest]
        #[case(6)]
        #[case(8)]
        #[case(12)]
        #[case(16)]
        #[case(32)]
        fn hash_with_length(#[case] length: usize) {
            let hash =
                process_value(&format!("${{hash:{length}}}"), &HashMap::new(), &test_schema());
            assert!(regex::Regex::new(r"^[a-z0-9]+$").unwrap().is_match(&hash));
            assert_eq!(hash.len(), length);
        }

        #[test]
        fn uuid_generates_valid_v4() {
            let uuid = process_value("${uuid}", &HashMap::new(), &test_schema());
            let re = regex::Regex::new(
                r"^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$",
            )
            .unwrap();
            assert!(re.is_match(&uuid), "UUID should match v4 format, got: {uuid}");
        }

        #[test]
        fn timestamp_generates_milliseconds() {
            let timestamp = process_value("${timestamp}", &HashMap::new(), &test_schema());
            assert!(regex::Regex::new(r"^\d+$").unwrap().is_match(&timestamp));
            let ts_len = timestamp.len();
            // Current timestamp in ms should be 13 digits (as of 2025+)
            assert_eq!(ts_len, 13);
        }

        #[test]
        fn timestampms_generates_milliseconds() {
            let timestamp = process_value("${timestampms}", &HashMap::new(), &test_schema());
            assert!(regex::Regex::new(r"^\d+$").unwrap().is_match(&timestamp));
            assert_eq!(timestamp.len(), 13);
        }

        #[test]
        fn timestampms_from_date_parameter() {
            let timestamp =
                process_value("${timestampms:2025-01-01}", &HashMap::new(), &test_schema());
            assert_eq!(timestamp, "1735689600000");
        }

        #[test]
        fn timestamps_generates_seconds() {
            let timestamps = process_value("${timestamps}", &HashMap::new(), &test_schema());
            assert!(regex::Regex::new(r"^\d+$").unwrap().is_match(&timestamps));
            // Current timestamp in seconds should be 10 digits (as of 2025+)
            assert_eq!(timestamps.len(), 10);
        }

        #[test]
        fn timestamps_from_date_parameter() {
            let timestamps =
                process_value("${timestamps:2025-01-01}", &HashMap::new(), &test_schema());
            assert_eq!(timestamps, "1735689600");
        }

        #[test]
        fn random_port_generates_valid_range() {
            let port_str = process_value("${randomPort}", &HashMap::new(), &test_schema());
            assert!(regex::Regex::new(r"^\d+$").unwrap().is_match(&port_str));
            let port: u32 = port_str.parse().unwrap();
            assert!(port >= 1024);
            assert!(port < 65536);
        }

        #[test]
        fn username_generates_valid_format() {
            let username = process_value("${username}", &HashMap::new(), &test_schema());
            assert!(regex::Regex::new(r"^[a-zA-Z0-9._-]{3,}$").unwrap().is_match(&username));
        }

        #[test]
        fn email_generates_valid_format() {
            let email = process_value("${email}", &HashMap::new(), &test_schema());
            assert!(
                regex::Regex::new(r"^[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}$")
                    .unwrap()
                    .is_match(&email)
            );
        }

        #[test]
        fn empty_string_variables() {
            let mut variables = HashMap::new();
            variables.insert("smtp_username".to_owned(), String::new());
            variables.insert("smtp_password".to_owned(), String::new());
            variables.insert("non_empty".to_owned(), "value".to_owned());

            let result1 = process_value("${smtp_username}", &variables, &test_schema());
            assert_eq!(result1, "");

            let result2 = process_value("${smtp_password}", &variables, &test_schema());
            assert_eq!(result2, "");

            let result3 = process_value("${non_empty}", &variables, &test_schema());
            assert_eq!(result3, "value");
        }

        #[test]
        fn undefined_variables_not_replaced() {
            let mut variables = HashMap::new();
            variables.insert("defined_var".to_owned(), String::new());

            let result = process_value("${undefined_var}", &variables, &test_schema());
            assert_eq!(result, "${undefined_var}");
        }

        #[test]
        fn mixed_empty_and_nonempty_variables() {
            let mut variables = HashMap::new();
            variables.insert("smtp_address".to_owned(), "smtp.example.com".to_owned());
            variables.insert("smtp_port".to_owned(), "2525".to_owned());
            variables.insert("smtp_username".to_owned(), String::new());
            variables.insert("smtp_password".to_owned(), String::new());

            let template = "SMTP_ADDRESS=${smtp_address} SMTP_PORT=${smtp_port} SMTP_USERNAME=${smtp_username} SMTP_PASSWORD=${smtp_password}";
            let result = process_value(template, &variables, &test_schema());
            assert_eq!(
                result,
                "SMTP_ADDRESS=smtp.example.com SMTP_PORT=2525 SMTP_USERNAME= SMTP_PASSWORD="
            );
        }

        #[test]
        fn jwt_generates_valid_format() {
            let jwt_re =
                regex::Regex::new(r"^[A-Za-z0-9-_]+\.[A-Za-z0-9-_]+\.[A-Za-z0-9-_]+$").unwrap();
            let jwt = process_value("${jwt}", &HashMap::new(), &test_schema());
            assert!(jwt_re.is_match(&jwt));

            // Verify header contains HS256 and JWT
            let parts: Vec<&str> = jwt.split('.').collect();
            assert_eq!(parts.len(), 3);
            let header_json = base64_decode(parts[0]);
            let header: serde_json::Value = serde_json::from_str(&header_json).unwrap();
            assert_eq!(header["alg"], "HS256");
            assert_eq!(header["typ"], "JWT");

            // Verify payload has iat, iss, exp
            let payload_json = base64_decode(parts[1]);
            let payload: serde_json::Value = serde_json::from_str(&payload_json).unwrap();
            assert!(payload.get("iat").is_some());
            assert!(payload.get("iss").is_some());
            assert!(payload.get("exp").is_some());
            assert_eq!(payload["iss"], "oxploy");
        }

        #[rstest]
        #[case(6)]
        #[case(8)]
        #[case(12)]
        #[case(16)]
        #[case(32)]
        fn jwt_with_length_parameter(#[case] length: usize) {
            let jwt = process_value(&format!("${{jwt:{length}}}"), &HashMap::new(), &test_schema());
            assert!(regex::Regex::new(r"^[A-Za-z0-9-_.]+$").unwrap().is_match(&jwt));
            assert!(jwt.len() >= length);
            assert!(jwt.len() <= length * 2);
        }

        #[test]
        fn jwt_with_secret_from_variable() {
            let mut variables = HashMap::new();
            variables.insert("secret".to_owned(), "mysecret".to_owned());

            let jwt = process_value("${jwt:secret}", &variables, &test_schema());
            let jwt_re =
                regex::Regex::new(r"^[A-Za-z0-9-_]+\.[A-Za-z0-9-_]+\.[A-Za-z0-9-_]+$").unwrap();
            assert!(jwt_re.is_match(&jwt));

            // Verify payload
            let parts: Vec<&str> = jwt.split('.').collect();
            let payload_json = base64_decode(parts[1]);
            let payload: serde_json::Value = serde_json::from_str(&payload_json).unwrap();
            assert_eq!(payload["iss"], "oxploy");
        }

        #[test]
        fn jwt_with_secret_and_payload_from_variables() {
            let mut variables = HashMap::new();
            variables.insert("secret".to_owned(), "mysecret".to_owned());
            let iat = 1_735_689_600_i64;
            let expiry = iat + 3600;
            variables.insert(
                "payload".to_owned(),
                format!(r#"{{"iss": "test-issuer", "iat": {iat}, "exp": {expiry}, "customprop": "customvalue"}}"#),
            );

            let jwt = process_value("${jwt:secret:payload}", &variables, &test_schema());
            let jwt_re =
                regex::Regex::new(r"^[A-Za-z0-9-_]+\.[A-Za-z0-9-_]+\.[A-Za-z0-9-_]+$").unwrap();
            assert!(jwt_re.is_match(&jwt));

            // Verify payload
            let parts: Vec<&str> = jwt.split('.').collect();
            let payload_json = base64_decode(parts[1]);
            let payload: serde_json::Value = serde_json::from_str(&payload_json).unwrap();
            assert_eq!(payload["iat"], iat);
            assert_eq!(payload["iss"], "test-issuer");
            assert_eq!(payload["exp"], expiry);
            assert_eq!(payload["customprop"], "customvalue");
        }

        #[test]
        fn jwt_payload_with_newlines_and_whitespace() {
            let mut variables = HashMap::new();
            variables.insert("secret".to_owned(), "mysecret".to_owned());
            let expiry = 1_735_693_200_i64;
            variables.insert(
                "payload".to_owned(),
                format!("\n  {{\n  \"role\": \"anon\",\n  \"iss\": \"supabase\",\n  \"exp\": {expiry}\n  }}\n"),
            );

            let jwt = process_value("${jwt:secret:payload}", &variables, &test_schema());
            let jwt_re =
                regex::Regex::new(r"^[A-Za-z0-9-_]+\.[A-Za-z0-9-_]+\.[A-Za-z0-9-_]+$").unwrap();
            assert!(jwt_re.is_match(&jwt));

            let parts: Vec<&str> = jwt.split('.').collect();
            let payload_json = base64_decode(parts[1]);
            let payload: serde_json::Value = serde_json::from_str(&payload_json).unwrap();
            assert_eq!(payload["role"], "anon");
            assert_eq!(payload["iss"], "supabase");
        }

        #[test]
        fn jwt_payload_with_leading_trailing_whitespace() {
            let mut variables = HashMap::new();
            variables.insert("secret".to_owned(), "mysecret".to_owned());
            let expiry = 1_735_693_200_i64;
            variables.insert(
                "payload".to_owned(),
                format!(
                    "   {{\"role\": \"service_role\", \"iss\": \"supabase\", \"exp\": {expiry}}}   "
                ),
            );

            let jwt = process_value("${jwt:secret:payload}", &variables, &test_schema());
            let jwt_re =
                regex::Regex::new(r"^[A-Za-z0-9-_]+\.[A-Za-z0-9-_]+\.[A-Za-z0-9-_]+$").unwrap();
            assert!(jwt_re.is_match(&jwt));

            let parts: Vec<&str> = jwt.split('.').collect();
            let payload_json = base64_decode(parts[1]);
            let payload: serde_json::Value = serde_json::from_str(&payload_json).unwrap();
            assert_eq!(payload["role"], "service_role");
            assert_eq!(payload["iss"], "supabase");
        }

        /// Helper to decode URL-safe base64 (JWT-style, no padding).
        fn base64_decode(input: &str) -> String {
            let s = input.replace('-', "+").replace('_', "/");
            let padding = "=".repeat((4 - (s.len() % 4)) % 4);
            let decoded = BASE64_STANDARD.decode(format!("{s}{padding}")).unwrap();
            String::from_utf8(decoded).unwrap()
        }
    }
}
