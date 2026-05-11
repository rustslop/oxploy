//! Maps to: dokploy/packages/server/src/utils/docker/compose/network.ts
//!
//! Network suffixing: renames root keys and updates service references.
//! `dokploy-network` is never suffixed.

#![allow(clippy::borrow_deref_ref, clippy::needless_raw_string_hashes)]

use crate::compose::randomize::add_suffix;
use crate::compose::{ComposeSpecification, DOKPLOY_NETWORK};
use std::collections::HashMap;

/// Apply suffix to all networks (root definitions + service references).
/// `dokploy-network` is never suffixed.
/// Maps to: dokploy addSuffixToAllNetworks
pub fn apply_suffix_to_all_networks(spec: &mut ComposeSpecification, suffix: &str) {
    let rename_map = suffix_root_networks(spec, suffix);
    suffix_service_networks(spec, &rename_map, suffix);
}

/// Add suffix to root-level network definition keys.
/// `dokploy-network` is preserved unchanged.
/// Maps to: dokploy addSuffixToNetworksRoot
fn suffix_root_networks(
    spec: &mut ComposeSpecification,
    suffix: &str,
) -> HashMap<String, String> {
    let Some(networks) = spec.networks.take() else {
        return HashMap::new();
    };

    let mut rename_map = HashMap::new();
    let mut new_networks = HashMap::new();

    for (name, def) in networks {
        if name == DOKPLOY_NETWORK {
            new_networks.insert(name.clone(), def);
            continue;
        }
        let new_name = add_suffix(&name, suffix);
        rename_map.insert(name, new_name.clone());
        new_networks.insert(new_name, def);
    }

    spec.networks = Some(new_networks);
    rename_map
}

/// Update network references in all services.
/// Handles array form, object with aliases, and object with simple networks.
/// `dokploy-network` references are preserved.
/// Maps to: dokploy addSuffixToServiceNetworks
fn suffix_service_networks(
    spec: &mut ComposeSpecification,
    rename_map: &HashMap<String, String>,
    suffix: &str,
) {
    let Some(services) = spec.services.as_mut() else {
        return;
    };

    for (_name, svc) in services.iter_mut() {
        let Some(networks) = svc.networks.take() else {
            continue;
        };

        svc.networks = Some(suffix_network_value(&networks, rename_map, suffix));
    }
}

/// Suffix network references in a YAML value (array or object).
fn suffix_network_value(
    networks: &serde_yaml::Value,
    rename_map: &HashMap<String, String>,
    suffix: &str,
) -> serde_yaml::Value {
    match networks {
        // Array form: ["frontend", "backend"]
        serde_yaml::Value::Sequence(arr) => {
            serde_yaml::Value::Sequence(
                arr.iter()
                    .map(|v| match v {
                        serde_yaml::Value::String(s) => {
                            serde_yaml::Value::String(rename_network(s, rename_map, suffix))
                        }
                        other => other.clone(),
                    })
                    .collect(),
            )
        }
        // Object form: { frontend: { aliases: [...] }, backend: null }
        serde_yaml::Value::Mapping(map) => {
            let mut new_map = serde_yaml::Mapping::new();
            for (k, v) in map {
                let new_k = match k {
                    serde_yaml::Value::String(s) => {
                        serde_yaml::Value::String(rename_network(s, rename_map, suffix))
                    }
                    other => other.clone(),
                };
                new_map.insert(new_k, v.clone());
            }
            serde_yaml::Value::Mapping(new_map)
        }
        other => other.clone(),
    }
}

/// Rename a network name, preserving `dokploy-network`.
fn rename_network(name: &str, rename_map: &HashMap<String, String>, suffix: &str) -> String {
    if name == DOKPLOY_NETWORK {
        return name.to_string();
    }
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
    fn root_network_keys_get_suffixed_except_dokploy() {
        let yaml = r#"
networks:
  frontend:
  backend:
    driver: bridge
  dokploy-network:
    external: true
"#;
        let mut spec = parse_compose(yaml).unwrap();
        let rename_map = suffix_root_networks(&mut spec, "a1b2c3d4");
        let nets = spec.networks.unwrap();
        assert!(nets.contains_key("frontend-a1b2c3d4"));
        assert!(nets.contains_key("backend-a1b2c3d4"));
        assert!(nets.contains_key("dokploy-network")); // preserved
        assert!(!nets.contains_key("frontend"));
        assert_eq!(rename_map.get("frontend").unwrap(), "frontend-a1b2c3d4");
        assert!(!rename_map.contains_key("dokploy-network"));
    }

    #[test]
    fn service_networks_array_form() {
        let yaml = r#"
services:
  app:
    image: nginx
    networks:
      - frontend
      - backend
      - dokploy-network
networks:
  frontend:
  backend:
  dokploy-network:
    external: true
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_networks(&mut spec, "a1b2c3d4");
        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let nets = app.networks.as_ref().unwrap();
        if let serde_yaml::Value::Sequence(arr) = nets {
            assert_eq!(arr[0], serde_yaml::Value::String("frontend-a1b2c3d4".into()));
            assert_eq!(arr[1], serde_yaml::Value::String("backend-a1b2c3d4".into()));
            assert_eq!(arr[2], serde_yaml::Value::String("dokploy-network".into()));
        } else {
            panic!("expected sequence");
        }
    }

    #[test]
    fn service_networks_object_with_aliases() {
        let yaml = r#"
services:
  app:
    image: nginx
    networks:
      frontend:
        aliases:
          - myapp
      dokploy-network: null
networks:
  frontend:
  dokploy-network:
    external: true
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_networks(&mut spec, "a1b2c3d4");
        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let nets = app.networks.as_ref().unwrap();
        if let serde_yaml::Value::Mapping(map) = nets {
            assert!(map.contains_key(&serde_yaml::Value::String("frontend-a1b2c3d4".into())));
            assert!(map.contains_key(&serde_yaml::Value::String("dokploy-network".into())));
            // aliases should be preserved
            let aliases_val = map
                .get(&serde_yaml::Value::String("frontend-a1b2c3d4".into()))
                .unwrap();
            if let serde_yaml::Value::Mapping(alias_map) = aliases_val {
                let aliases = alias_map
                    .get(&serde_yaml::Value::String("aliases".into()))
                    .unwrap();
                assert_eq!(
                    aliases,
                    &serde_yaml::Value::Sequence(vec![serde_yaml::Value::String(
                        "myapp".into()
                    )])
                );
            }
        } else {
            panic!("expected mapping");
        }
    }

    #[test]
    fn service_networks_object_simple() {
        let yaml = r#"
services:
  app:
    image: nginx
    networks:
      frontend: null
      backend: null
networks:
  frontend:
  backend:
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_networks(&mut spec, "a1b2c3d4");
        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let nets = app.networks.as_ref().unwrap();
        if let serde_yaml::Value::Mapping(map) = nets {
            assert!(map.contains_key(&serde_yaml::Value::String("frontend-a1b2c3d4".into())));
            assert!(map.contains_key(&serde_yaml::Value::String("backend-a1b2c3d4".into())));
        } else {
            panic!("expected mapping");
        }
    }

    #[test]
    fn no_networks_is_noop() {
        let mut spec = ComposeSpecification::default();
        apply_suffix_to_all_networks(&mut spec, "a1b2c3d4");
        assert!(spec.networks.is_none());
    }

    #[test]
    fn dokploy_network_alone_unchanged() {
        let yaml = r#"
networks:
  dokploy-network:
    external: true
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_networks(&mut spec, "a1b2c3d4");
        let nets = spec.networks.unwrap();
        assert!(nets.contains_key("dokploy-network"));
        assert_eq!(nets.len(), 1);
    }
}
