//! Maps to: dokploy/packages/server/src/utils/docker/collision/root-network.ts
//!
//! Adds dokploy-network or app-name networks for isolated deployments.

#![allow(clippy::borrow_deref_ref, clippy::needless_raw_string_hashes)]

use crate::compose::{ComposeSpecification, DOKPLOY_NETWORK, NetworkDefinition};

/// Add the dokploy-network to all services and root networks.
/// Used when injecting the shared proxy network for Traefik routing.
/// Maps to: dokploy addDokployNetworkToRoot + addDokployNetworkToService
pub fn add_dokploy_network(spec: &mut ComposeSpecification) {
    // Add to root networks if not present
    let networks = spec.networks.get_or_insert_with(Default::default);
    if !networks.contains_key(DOKPLOY_NETWORK) {
        let def = NetworkDefinition {
            external: Some(serde_yaml::Value::Bool(true)),
            ..Default::default()
        };
        networks.insert(DOKPLOY_NETWORK.to_string(), def);
    }

    // Add to each service's networks
    let Some(services) = spec.services.as_mut() else {
        return;
    };

    for (_name, svc) in services.iter_mut() {
        add_network_to_service(svc, DOKPLOY_NETWORK);
    }
}

/// Add an app-name-based network for isolated deployments.
///
/// Creates an external network named after the app and adds it to all services.
/// Maps to: dokploy `addAppNameToRootNetwork` + `addAppNameToServiceNetworks`
pub fn add_app_network(spec: &mut ComposeSpecification, app_name: &str) {
    // Add to root networks
    let networks = spec.networks.get_or_insert_with(Default::default);
    if !networks.contains_key(app_name) {
        let def = NetworkDefinition {
            external: Some(serde_yaml::Value::Bool(true)),
            name: Some(app_name.to_string()),
            ..Default::default()
        };
        networks.insert(app_name.to_string(), def);
    }

    // Add to each service's networks
    let Some(services) = spec.services.as_mut() else {
        return;
    };

    for (_name, svc) in services.iter_mut() {
        add_network_to_service(svc, app_name);
    }
}

/// Add a network reference to a service's networks field.
fn add_network_to_service(svc: &mut crate::compose::ServiceDefinition, network_name: &str) {
    match svc.networks {
        None => {
            // No networks yet: create array with just this network
            svc.networks = Some(serde_yaml::Value::Sequence(vec![serde_yaml::Value::String(
                network_name.to_string(),
            )]));
        }
        Some(ref mut nets) => {
            match nets {
                // Array form: check if already present, add if not
                serde_yaml::Value::Sequence(arr) => {
                    let exists = arr.iter().any(|v| match v {
                        serde_yaml::Value::String(s) => s == network_name,
                        _ => false,
                    });
                    if !exists {
                        arr.push(serde_yaml::Value::String(network_name.to_string()));
                    }
                }
                // Object form: add key with null value if not present
                serde_yaml::Value::Mapping(map) => {
                    let key = serde_yaml::Value::String(network_name.to_string());
                    if !map.contains_key(&key) {
                        map.insert(key, serde_yaml::Value::Null);
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::compose::parse_compose;

    #[test]
    fn add_dokploy_network_to_empty_spec() {
        let yaml = r#"
services:
  app:
    image: nginx
"#;
        let mut spec = parse_compose(yaml).unwrap();
        add_dokploy_network(&mut spec);

        // Root networks should have dokploy-network
        let nets = spec.networks.as_ref().unwrap();
        assert!(nets.contains_key(DOKPLOY_NETWORK));
        let dn = nets.get(DOKPLOY_NETWORK).unwrap();
        assert_eq!(dn.external, Some(serde_yaml::Value::Bool(true)));

        // Service should reference it
        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let svc_nets = app.networks.as_ref().unwrap();
        if let serde_yaml::Value::Sequence(arr) = svc_nets {
            assert!(arr.contains(&serde_yaml::Value::String(DOKPLOY_NETWORK.to_string())));
        } else {
            panic!("expected sequence");
        }
    }

    #[test]
    fn add_dokploy_network_to_existing_networks() {
        let yaml = r#"
services:
  app:
    image: nginx
    networks:
      - frontend
networks:
  frontend:
"#;
        let mut spec = parse_compose(yaml).unwrap();
        add_dokploy_network(&mut spec);

        let nets = spec.networks.as_ref().unwrap();
        assert!(nets.contains_key("frontend"));
        assert!(nets.contains_key(DOKPLOY_NETWORK));

        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let svc_nets = app.networks.as_ref().unwrap();
        if let serde_yaml::Value::Sequence(arr) = svc_nets {
            assert_eq!(arr.len(), 2);
            assert!(arr.contains(&serde_yaml::Value::String("frontend".into())));
            assert!(arr.contains(&serde_yaml::Value::String(DOKPLOY_NETWORK.into())));
        }
    }

    #[test]
    fn add_dokploy_network_idempotent() {
        let yaml = r#"
services:
  app:
    image: nginx
    networks:
      - dokploy-network
networks:
  dokploy-network:
    external: true
"#;
        let mut spec = parse_compose(yaml).unwrap();
        add_dokploy_network(&mut spec);

        let nets = spec.networks.as_ref().unwrap();
        assert_eq!(nets.len(), 1); // not duplicated

        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let svc_nets = app.networks.as_ref().unwrap();
        if let serde_yaml::Value::Sequence(arr) = svc_nets {
            assert_eq!(arr.len(), 1); // not duplicated
        }
    }

    #[test]
    fn add_app_network_object_form() {
        let yaml = r#"
services:
  app:
    image: nginx
    networks:
      frontend:
        aliases:
          - web
"#;
        let mut spec = parse_compose(yaml).unwrap();
        add_app_network(&mut spec, "myapp-net");

        let nets = spec.networks.as_ref().unwrap();
        assert!(nets.contains_key("myapp-net"));

        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let svc_nets = app.networks.as_ref().unwrap();
        if let serde_yaml::Value::Mapping(map) = svc_nets {
            assert!(map.contains_key(&serde_yaml::Value::String("frontend".into())));
            assert!(map.contains_key(&serde_yaml::Value::String("myapp-net".into())));
        }
    }

    // -----------------------------------------------------------------------
    // `default` network addition alongside `dokploy-network`
    // (mirrors Dokploy network-service.test.ts addDokployNetworkToService)
    // -----------------------------------------------------------------------

    #[test]
    fn add_dokploy_network_to_empty_array_adds_network() {
        let yaml = r#"
services:
  app:
    image: nginx
"#;
        let mut spec = parse_compose(yaml).unwrap();
        add_dokploy_network(&mut spec);

        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let svc_nets = app.networks.as_ref().unwrap();
        if let serde_yaml::Value::Sequence(arr) = svc_nets {
            assert!(
                arr.contains(&serde_yaml::Value::String(DOKPLOY_NETWORK.to_string())),
                "dokploy-network should be added to empty service networks"
            );
        } else {
            panic!("expected sequence");
        }
    }

    #[test]
    fn add_dokploy_network_no_duplicate_when_present() {
        let yaml = r#"
services:
  app:
    image: nginx
    networks:
      - dokploy-network
networks:
  dokploy-network:
    external: true
"#;
        let mut spec = parse_compose(yaml).unwrap();
        add_dokploy_network(&mut spec);

        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let svc_nets = app.networks.as_ref().unwrap();
        if let serde_yaml::Value::Sequence(arr) = svc_nets {
            let count = arr
                .iter()
                .filter(|v| *v == &serde_yaml::Value::String(DOKPLOY_NETWORK.to_string()))
                .count();
            assert_eq!(count, 1, "dokploy-network should not be duplicated");
        } else {
            panic!("expected sequence");
        }
    }

    #[test]
    fn add_dokploy_network_to_existing_array() {
        let yaml = r#"
services:
  app:
    image: nginx
    networks:
      - other-network
"#;
        let mut spec = parse_compose(yaml).unwrap();
        add_dokploy_network(&mut spec);

        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let svc_nets = app.networks.as_ref().unwrap();
        if let serde_yaml::Value::Sequence(arr) = svc_nets {
            assert!(arr.contains(&serde_yaml::Value::String("other-network".into())));
            assert!(arr.contains(&serde_yaml::Value::String(DOKPLOY_NETWORK.into())));
        } else {
            panic!("expected sequence");
        }
    }

    #[test]
    fn add_dokploy_network_to_object_form_networks() {
        let yaml = r#"
services:
  app:
    image: nginx
    networks:
      other-network: {}
"#;
        let mut spec = parse_compose(yaml).unwrap();
        add_dokploy_network(&mut spec);

        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let svc_nets = app.networks.as_ref().unwrap();
        if let serde_yaml::Value::Mapping(map) = svc_nets {
            assert!(map.contains_key(&serde_yaml::Value::String("other-network".into())));
            assert!(map.contains_key(&serde_yaml::Value::String(DOKPLOY_NETWORK.into())));
        } else {
            panic!("expected mapping");
        }
    }
}
