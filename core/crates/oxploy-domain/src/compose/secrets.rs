//! Maps to: dokploy/packages/server/src/utils/docker/compose/secrets.ts
//!
//! Secret suffixing: renames root keys and updates service references.

#![allow(clippy::borrow_deref_ref, clippy::needless_raw_string_hashes)]

use crate::compose::randomize::add_suffix;
use crate::compose::ComposeSpecification;
use std::collections::HashMap;

/// Apply suffix to all secrets (root definitions + service references).
/// Maps to: dokploy addSuffixToAllSecrets
pub fn apply_suffix_to_all_secrets(spec: &mut ComposeSpecification, suffix: &str) {
    let rename_map = suffix_root_secrets(spec, suffix);
    suffix_service_secrets(spec, &rename_map, suffix);
}

/// Add suffix to root-level secret definition keys.
/// Maps to: dokploy addSuffixToSecretsRoot
fn suffix_root_secrets(
    spec: &mut ComposeSpecification,
    suffix: &str,
) -> HashMap<String, String> {
    let Some(secrets) = spec.secrets.take() else {
        return HashMap::new();
    };

    let mut rename_map = HashMap::new();
    let mut new_secrets = HashMap::new();

    for (name, def) in secrets {
        let new_name = add_suffix(&name, suffix);
        rename_map.insert(name, new_name.clone());
        new_secrets.insert(new_name, def);
    }

    spec.secrets = Some(new_secrets);
    rename_map
}

/// Update secret references in all services.
/// Handles both string form and object form with `source` key.
/// Maps to: dokploy addSuffixToSecretsInServices
fn suffix_service_secrets(
    spec: &mut ComposeSpecification,
    rename_map: &HashMap<String, String>,
    suffix: &str,
) {
    let Some(services) = spec.services.as_mut() else {
        return;
    };

    for (_name, svc) in services.iter_mut() {
        let Some(secrets) = svc.secrets.take() else {
            continue;
        };

        svc.secrets = Some(suffix_secrets_value(&secrets, rename_map, suffix));
    }
}

/// Suffix secret references in a YAML value (array of strings or objects).
fn suffix_secrets_value(
    secrets: &serde_yaml::Value,
    rename_map: &HashMap<String, String>,
    suffix: &str,
) -> serde_yaml::Value {
    match secrets {
        serde_yaml::Value::Sequence(arr) => {
            serde_yaml::Value::Sequence(
                arr.iter()
                    .map(|v| suffix_secret_item(v, rename_map, suffix))
                    .collect(),
            )
        }
        other => other.clone(),
    }
}

/// Suffix a single secret reference (string or object).
fn suffix_secret_item(
    item: &serde_yaml::Value,
    rename_map: &HashMap<String, String>,
    suffix: &str,
) -> serde_yaml::Value {
    match item {
        // String form: just the secret name
        serde_yaml::Value::String(s) => {
            serde_yaml::Value::String(rename_secret(s, rename_map, suffix))
        }
        // Object form: { source: "name", target: "/path", ... }
        serde_yaml::Value::Mapping(map) => {
            let mut new_map = map.clone();
            if let Some(serde_yaml::Value::String(source)) =
                map.get(serde_yaml::Value::String("source".into()))
            {
                new_map.insert(
                    serde_yaml::Value::String("source".into()),
                    serde_yaml::Value::String(rename_secret(source, rename_map, suffix)),
                );
            }
            serde_yaml::Value::Mapping(new_map)
        }
        other => other.clone(),
    }
}

/// Rename a secret using the rename map or falling back to suffix.
fn rename_secret(name: &str, rename_map: &HashMap<String, String>, suffix: &str) -> String {
    rename_map
        .get(name)
        .cloned()
        .unwrap_or_else(|| add_suffix(name, suffix))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::compose::parse_compose;

    #[test]
    fn root_secret_keys_get_suffixed() {
        let yaml = r#"
secrets:
  db_password:
    file: ./db_password.txt
  api_key:
    environment: API_KEY
"#;
        let mut spec = parse_compose(yaml).unwrap();
        let rename_map = suffix_root_secrets(&mut spec, "a1b2c3d4");
        let secrets = spec.secrets.unwrap();
        assert!(secrets.contains_key("db_password-a1b2c3d4"));
        assert!(secrets.contains_key("api_key-a1b2c3d4"));
        assert_eq!(
            rename_map.get("db_password").unwrap(),
            "db_password-a1b2c3d4"
        );
    }

    #[test]
    fn service_secrets_string_form() {
        let yaml = r#"
services:
  app:
    image: nginx
    secrets:
      - db_password
      - api_key
secrets:
  db_password:
    file: ./db_password.txt
  api_key:
    environment: API_KEY
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_secrets(&mut spec, "a1b2c3d4");
        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let secrets = app.secrets.as_ref().unwrap();
        if let serde_yaml::Value::Sequence(arr) = secrets {
            assert_eq!(
                arr[0],
                serde_yaml::Value::String("db_password-a1b2c3d4".into())
            );
            assert_eq!(
                arr[1],
                serde_yaml::Value::String("api_key-a1b2c3d4".into())
            );
        } else {
            panic!("expected sequence");
        }
    }

    #[test]
    fn service_secrets_object_form() {
        let yaml = r#"
services:
  app:
    image: nginx
    secrets:
      - source: db_password
        target: /run/secrets/db_pass
secrets:
  db_password:
    file: ./db_password.txt
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_secrets(&mut spec, "a1b2c3d4");
        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let secrets = app.secrets.as_ref().unwrap();
        if let serde_yaml::Value::Sequence(arr) = secrets {
            if let serde_yaml::Value::Mapping(map) = &arr[0] {
                assert_eq!(
                    map.get(serde_yaml::Value::String("source".into())),
                    Some(&serde_yaml::Value::String("db_password-a1b2c3d4".into()))
                );
                assert_eq!(
                    map.get(&serde_yaml::Value::String("target".into())),
                    Some(&serde_yaml::Value::String("/run/secrets/db_pass".into()))
                );
            } else {
                panic!("expected mapping");
            }
        } else {
            panic!("expected sequence");
        }
    }

    #[test]
    fn no_secrets_is_noop() {
        let mut spec = ComposeSpecification::default();
        apply_suffix_to_all_secrets(&mut spec, "a1b2c3d4");
        assert!(spec.secrets.is_none());
    }
}
