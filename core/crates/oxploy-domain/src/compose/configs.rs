//! Maps to: dokploy/packages/server/src/utils/docker/compose/configs.ts
//!
//! Config suffixing: renames root keys and updates service references.

#![allow(clippy::borrow_deref_ref, clippy::needless_raw_string_hashes)]

use crate::compose::ComposeSpecification;
use crate::compose::randomize::add_suffix;
use std::collections::HashMap;

/// Apply suffix to all configs (root definitions + service references).
/// Maps to: dokploy addSuffixToAllConfigs
pub fn apply_suffix_to_all_configs(spec: &mut ComposeSpecification, suffix: &str) {
    let rename_map = suffix_root_configs(spec, suffix);
    suffix_service_configs(spec, &rename_map, suffix);
}

/// Add suffix to root-level config definition keys.
/// Maps to: dokploy addSuffixToConfigsRoot
fn suffix_root_configs(spec: &mut ComposeSpecification, suffix: &str) -> HashMap<String, String> {
    let Some(configs) = spec.configs.take() else {
        return HashMap::new();
    };

    let mut rename_map = HashMap::new();
    let mut new_configs = HashMap::new();

    for (name, def) in configs {
        let new_name = add_suffix(&name, suffix);
        rename_map.insert(name, new_name.clone());
        new_configs.insert(new_name, def);
    }

    spec.configs = Some(new_configs);
    rename_map
}

/// Update config references in all services.
/// Handles both string form and object form with `source` key.
/// Maps to: dokploy addSuffixToConfigsInServices
fn suffix_service_configs(
    spec: &mut ComposeSpecification,
    rename_map: &HashMap<String, String>,
    suffix: &str,
) {
    let Some(services) = spec.services.as_mut() else {
        return;
    };

    for (_name, svc) in services.iter_mut() {
        let Some(configs) = svc.configs.take() else {
            continue;
        };

        svc.configs = Some(suffix_configs_value(&configs, rename_map, suffix));
    }
}

/// Suffix config references in a YAML value (array of strings or objects).
fn suffix_configs_value(
    configs: &serde_yaml::Value,
    rename_map: &HashMap<String, String>,
    suffix: &str,
) -> serde_yaml::Value {
    match configs {
        serde_yaml::Value::Sequence(arr) => serde_yaml::Value::Sequence(
            arr.iter().map(|v| suffix_config_item(v, rename_map, suffix)).collect(),
        ),
        other => other.clone(),
    }
}

/// Suffix a single config reference (string or object).
fn suffix_config_item(
    item: &serde_yaml::Value,
    rename_map: &HashMap<String, String>,
    suffix: &str,
) -> serde_yaml::Value {
    match item {
        // String form
        serde_yaml::Value::String(s) => {
            serde_yaml::Value::String(rename_config(s, rename_map, suffix))
        }
        // Object form: { source: "name", target: "/path" }
        serde_yaml::Value::Mapping(map) => {
            let mut new_map = map.clone();
            if let Some(serde_yaml::Value::String(source)) =
                map.get(serde_yaml::Value::String("source".into()))
            {
                new_map.insert(
                    serde_yaml::Value::String("source".into()),
                    serde_yaml::Value::String(rename_config(source, rename_map, suffix)),
                );
            }
            serde_yaml::Value::Mapping(new_map)
        }
        other => other.clone(),
    }
}

/// Rename a config using the rename map or falling back to suffix.
fn rename_config(name: &str, rename_map: &HashMap<String, String>, suffix: &str) -> String {
    rename_map.get(name).cloned().unwrap_or_else(|| add_suffix(name, suffix))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::compose::parse_compose;

    #[test]
    fn root_config_keys_get_suffixed() {
        let yaml = r#"
configs:
  nginx_conf:
    file: ./nginx.conf
  app_config:
    file: ./config.json
"#;
        let mut spec = parse_compose(yaml).unwrap();
        let rename_map = suffix_root_configs(&mut spec, "a1b2c3d4");
        let configs = spec.configs.unwrap();
        assert!(configs.contains_key("nginx_conf-a1b2c3d4"));
        assert!(configs.contains_key("app_config-a1b2c3d4"));
        assert_eq!(rename_map.get("nginx_conf").unwrap(), "nginx_conf-a1b2c3d4");
    }

    #[test]
    fn service_configs_string_form() {
        let yaml = r#"
services:
  app:
    image: nginx
    configs:
      - nginx_conf
      - app_config
configs:
  nginx_conf:
    file: ./nginx.conf
  app_config:
    file: ./config.json
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_configs(&mut spec, "a1b2c3d4");
        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let configs = app.configs.as_ref().unwrap();
        if let serde_yaml::Value::Sequence(arr) = configs {
            assert_eq!(arr[0], serde_yaml::Value::String("nginx_conf-a1b2c3d4".into()));
            assert_eq!(arr[1], serde_yaml::Value::String("app_config-a1b2c3d4".into()));
        } else {
            panic!("expected sequence");
        }
    }

    #[test]
    fn service_configs_object_form() {
        let yaml = r#"
services:
  app:
    image: nginx
    configs:
      - source: nginx_conf
        target: /etc/nginx/nginx.conf
configs:
  nginx_conf:
    file: ./nginx.conf
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_configs(&mut spec, "a1b2c3d4");
        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let configs = app.configs.as_ref().unwrap();
        if let serde_yaml::Value::Sequence(arr) = configs {
            if let serde_yaml::Value::Mapping(map) = &arr[0] {
                assert_eq!(
                    map.get(serde_yaml::Value::String("source".into())),
                    Some(&serde_yaml::Value::String("nginx_conf-a1b2c3d4".into()))
                );
                assert_eq!(
                    map.get(&serde_yaml::Value::String("target".into())),
                    Some(&serde_yaml::Value::String("/etc/nginx/nginx.conf".into()))
                );
            }
        } else {
            panic!("expected sequence");
        }
    }

    #[test]
    fn no_configs_is_noop() {
        let mut spec = ComposeSpecification::default();
        apply_suffix_to_all_configs(&mut spec, "a1b2c3d4");
        assert!(spec.configs.is_none());
    }

    // -----------------------------------------------------------------------
    // Config definition property preservation (mirrors Dokploy config.test.ts)
    // -----------------------------------------------------------------------

    #[test]
    fn config_external_property_preserved() {
        let yaml = r#"
services:
  web:
    image: nginx
    configs:
      - source: web_config
        target: /etc/nginx/nginx.conf
configs:
  web_config:
    external: true
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_configs(&mut spec, "testhash");
        let configs = spec.configs.as_ref().unwrap();
        let def = configs.get("web_config-testhash").unwrap();
        assert_eq!(def.external, Some(serde_yaml::Value::Bool(true)));
    }

    #[test]
    fn config_environment_property_preserved() {
        let yaml = r#"
services:
  db:
    image: postgres
    configs:
      - source: db_config
        target: /etc/postgresql/postgresql.conf
configs:
  db_config:
    environment: dev
    file: ./db-config.yml
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_configs(&mut spec, "testhash");
        let configs = spec.configs.as_ref().unwrap();
        let def = configs.get("db_config-testhash").unwrap();
        assert_eq!(def.environment, Some("dev".to_owned()));
        assert_eq!(def.file, Some("./db-config.yml".to_owned()));
    }

    #[test]
    fn config_template_driver_property_preserved() {
        let yaml = r#"
services:
  web:
    image: nginx
    configs:
      - source: web_config
        target: /etc/nginx/nginx.conf
configs:
  web_config:
    file: ./web-config.yml
    template_driver: golang
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_configs(&mut spec, "testhash");
        let configs = spec.configs.as_ref().unwrap();
        let def = configs.get("web_config-testhash").unwrap();
        assert_eq!(def.template_driver, Some("golang".to_owned()));
    }

    #[test]
    fn config_labels_property_preserved_via_extra() {
        let yaml = r#"
services:
  app:
    image: node
    configs:
      - source: app_config
        target: /usr/src/app/config.json
configs:
  app_config:
    file: ./app-config.json
    labels:
      - app=frontend
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_configs(&mut spec, "testhash");
        let configs = spec.configs.as_ref().unwrap();
        let def = configs.get("app_config-testhash").unwrap();
        // Labels go into extra via #[serde(flatten)]
        assert!(def.extra.contains_key("labels"));
    }

    #[test]
    fn multiple_configs_with_mixed_properties_all_preserved() {
        let yaml = r#"
services:
  web:
    image: nginx
    configs:
      - source: web_config
        target: /etc/nginx/nginx.conf
  app:
    image: node
    configs:
      - source: app_config
        target: /usr/src/app/config.json
  db:
    image: postgres
    configs:
      - source: db_config
        target: /etc/postgresql/postgresql.conf
configs:
  web_config:
    external: true
  app_config:
    file: ./app-config.json
  db_config:
    environment: dev
    file: ./db-config.yml
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_configs(&mut spec, "testhash");
        let configs = spec.configs.as_ref().unwrap();

        // web_config should have external: true
        let web = configs.get("web_config-testhash").unwrap();
        assert_eq!(web.external, Some(serde_yaml::Value::Bool(true)));

        // app_config should have file
        let app = configs.get("app_config-testhash").unwrap();
        assert_eq!(app.file, Some("./app-config.json".to_owned()));

        // db_config should have both environment and file
        let db = configs.get("db_config-testhash").unwrap();
        assert_eq!(db.environment, Some("dev".to_owned()));
        assert_eq!(db.file, Some("./db-config.yml".to_owned()));
    }

    #[test]
    fn config_template_driver_and_labels_together() {
        let yaml = r#"
services:
  web:
    image: nginx
    configs:
      - source: web_config
        target: /etc/nginx/nginx.conf
  app:
    image: node
    configs:
      - source: app_config
        target: /usr/src/app/config.json
configs:
  web_config:
    file: ./web-config.yml
    template_driver: golang
  app_config:
    file: ./app-config.json
    labels:
      - app=frontend
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_configs(&mut spec, "testhash");
        let configs = spec.configs.as_ref().unwrap();

        let web = configs.get("web_config-testhash").unwrap();
        assert_eq!(web.template_driver, Some("golang".to_owned()));

        let app = configs.get("app_config-testhash").unwrap();
        assert!(app.extra.contains_key("labels"));
    }
}
