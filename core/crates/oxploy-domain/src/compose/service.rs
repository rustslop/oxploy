//! Maps to: dokploy/packages/server/src/utils/docker/compose/service.ts
//!
//! Service name suffixing: renames keys and updates cross-references
//! (`depends_on`, `container_name`, `links`, `extends`, `volumes_from`).

#![allow(clippy::borrow_deref_ref, clippy::needless_raw_string_hashes)]

use crate::compose::randomize::add_suffix;
use crate::compose::ComposeSpecification;
use std::collections::HashMap;

/// Add suffix to all service names in the specification.
/// Renames service keys and updates all cross-service references.
/// Maps to: dokploy addSuffixToAllServiceNames
pub fn apply_suffix_to_all_services(spec: &mut ComposeSpecification, suffix: &str) {
    let Some(services) = spec.services.take() else {
        return;
    };

    // Build old-name -> new-name mapping
    let rename_map: HashMap<String, String> = services
        .keys()
        .map(|k| (k.clone(), add_suffix(k, suffix)))
        .collect();

    // Rename service keys and update internal references
    let mut new_services = HashMap::new();
    for (name, mut svc) in services {
        // Update container_name
        if let Some(cn) = &svc.container_name {
            if let Some(new_name) = rename_map.get(cn) {
                svc.container_name = Some(new_name.clone());
            } else {
                svc.container_name = Some(add_suffix(cn, suffix));
            }
        }

        // Update depends_on (array form)
        if let Some(deps) = &svc.depends_on {
            svc.depends_on = Some(update_depends_on(deps, &rename_map, suffix));
        }

        // Update links
        if let Some(links) = &svc.links {
            svc.links = Some(
                links
                    .iter()
                    .map(|l| {
                        rename_map
                            .get(l)
                            .cloned()
                            .unwrap_or_else(|| add_suffix(l, suffix))
                    })
                    .collect(),
            );
        }

        // Update extends
        if let Some(extends) = &svc.extends {
            svc.extends = Some(update_extends(extends, &rename_map, suffix));
        }

        // Update volumes_from
        if let Some(vf) = &svc.volumes_from {
            svc.volumes_from = Some(
                vf.iter()
                    .map(|v| {
                        rename_map
                            .get(v)
                            .cloned()
                            .unwrap_or_else(|| add_suffix(v, suffix))
                    })
                    .collect(),
            );
        }

        let new_name = rename_map.get(&name).cloned().unwrap_or(name);
        new_services.insert(new_name, svc);
    }

    spec.services = Some(new_services);
}

/// Update `depends_on` value. Handles both array and object forms.
fn update_depends_on(
    deps: &serde_yaml::Value,
    rename_map: &HashMap<String, String>,
    suffix: &str,
) -> serde_yaml::Value {
    match deps {
        serde_yaml::Value::Sequence(arr) => {
            serde_yaml::Value::Sequence(
                arr.iter()
                    .map(|v| match v {
                        serde_yaml::Value::String(s) => {
                            serde_yaml::Value::String(rename_service(s, rename_map, suffix))
                        }
                        other => other.clone(),
                    })
                    .collect(),
            )
        }
        serde_yaml::Value::Mapping(map) => {
            let mut new_map = serde_yaml::Mapping::new();
            for (k, v) in map {
                let new_k = match k {
                    serde_yaml::Value::String(s) => {
                        serde_yaml::Value::String(rename_service(s, rename_map, suffix))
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

/// Update extends value. Handles both string and object forms.
fn update_extends(
    extends: &serde_yaml::Value,
    rename_map: &HashMap<String, String>,
    suffix: &str,
) -> serde_yaml::Value {
    match extends {
        serde_yaml::Value::String(s) => {
            serde_yaml::Value::String(rename_service(s, rename_map, suffix))
        }
        serde_yaml::Value::Mapping(map) => {
            let mut new_map = serde_yaml::Mapping::new();
            for (k, v) in map {
                if k == "service" {
                    if let serde_yaml::Value::String(s) = v {
                        new_map.insert(
                            k.clone(),
                            serde_yaml::Value::String(rename_service(s, rename_map, suffix)),
                        );
                    } else {
                        new_map.insert(k.clone(), v.clone());
                    }
                } else {
                    new_map.insert(k.clone(), v.clone());
                }
            }
            serde_yaml::Value::Mapping(new_map)
        }
        other => other.clone(),
    }
}

/// Rename a single service name using the rename map, falling back to suffixing.
fn rename_service(name: &str, rename_map: &HashMap<String, String>, suffix: &str) -> String {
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

    fn test_spec() -> ComposeSpecification {
        parse_compose(
            r#"
services:
  web:
    image: nginx
    depends_on:
      - db
    links:
      - db
  db:
    image: postgres
    container_name: mydb
"#,
        )
        .unwrap()
    }

    #[test]
    fn service_names_get_suffixed() {
        let mut spec = test_spec();
        apply_suffix_to_all_services(&mut spec, "a1b2c3d4");
        let services = spec.services.unwrap();
        assert!(services.contains_key("web-a1b2c3d4"));
        assert!(services.contains_key("db-a1b2c3d4"));
        assert!(!services.contains_key("web"));
        assert!(!services.contains_key("db"));
    }

    #[test]
    fn container_name_gets_suffixed() {
        let mut spec = test_spec();
        apply_suffix_to_all_services(&mut spec, "a1b2c3d4");
        let db = spec.services.as_ref().unwrap().get("db-a1b2c3d4").unwrap();
        assert_eq!(db.container_name.as_deref(), Some("mydb-a1b2c3d4"));
    }

    #[test]
    fn depends_on_array_gets_suffixed() {
        let mut spec = test_spec();
        apply_suffix_to_all_services(&mut spec, "a1b2c3d4");
        let web = spec.services.as_ref().unwrap().get("web-a1b2c3d4").unwrap();
        let deps = web.depends_on.as_ref().unwrap();
        if let serde_yaml::Value::Sequence(arr) = deps {
            assert_eq!(arr.len(), 1);
            assert_eq!(arr[0], serde_yaml::Value::String("db-a1b2c3d4".into()));
        } else {
            panic!("expected sequence");
        }
    }

    #[test]
    fn depends_on_object_gets_suffixed() {
        let yaml = r#"
services:
  web:
    image: nginx
    depends_on:
      db:
        condition: service_healthy
      redis:
        condition: service_started
  db:
    image: postgres
  redis:
    image: redis
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_services(&mut spec, "abcd1234");
        let web = spec
            .services
            .as_ref()
            .unwrap()
            .get("web-abcd1234")
            .unwrap();
        let deps = web.depends_on.as_ref().unwrap();
        if let serde_yaml::Value::Mapping(map) = deps {
            assert!(map.contains_key(&serde_yaml::Value::String("db-abcd1234".into())));
            assert!(map.contains_key(&serde_yaml::Value::String("redis-abcd1234".into())));
        } else {
            panic!("expected mapping");
        }
    }

    #[test]
    fn links_get_suffixed() {
        let mut spec = test_spec();
        apply_suffix_to_all_services(&mut spec, "a1b2c3d4");
        let web = spec.services.as_ref().unwrap().get("web-a1b2c3d4").unwrap();
        let links = web.links.as_ref().unwrap();
        assert_eq!(links[0], "db-a1b2c3d4");
    }

    #[test]
    fn extends_string_gets_suffixed() {
        let yaml = r#"
services:
  web:
    extends: base
    image: nginx
  base:
    image: alpine
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_services(&mut spec, "x1y2z3w4");
        let web = spec
            .services
            .as_ref()
            .unwrap()
            .get("web-x1y2z3w4")
            .unwrap();
        assert_eq!(
            web.extends,
            Some(serde_yaml::Value::String("base-x1y2z3w4".into()))
        );
    }

    #[test]
    fn extends_object_gets_suffixed() {
        let yaml = r#"
services:
  web:
    extends:
      service: base
      file: base.yml
    image: nginx
  base:
    image: alpine
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_services(&mut spec, "x1y2z3w4");
        let web = spec
            .services
            .as_ref()
            .unwrap()
            .get("web-x1y2z3w4")
            .unwrap();
        if let serde_yaml::Value::Mapping(map) = web.extends.as_ref().unwrap() {
            assert_eq!(
                map.get(&serde_yaml::Value::String("service".into())),
                Some(&serde_yaml::Value::String("base-x1y2z3w4".into()))
            );
            assert_eq!(
                map.get(&serde_yaml::Value::String("file".into())),
                Some(&serde_yaml::Value::String("base.yml".into()))
            );
        } else {
            panic!("expected mapping");
        }
    }

    #[test]
    fn volumes_from_get_suffixed() {
        let yaml = r#"
services:
  web:
    image: nginx
    volumes_from:
      - data
  data:
    image: busybox
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_services(&mut spec, "a1b2c3d4");
        let web = spec.services.as_ref().unwrap().get("web-a1b2c3d4").unwrap();
        let vf = web.volumes_from.as_ref().unwrap();
        assert_eq!(vf[0], "data-a1b2c3d4");
    }

    #[test]
    fn no_services_is_noop() {
        let mut spec = ComposeSpecification::default();
        apply_suffix_to_all_services(&mut spec, "a1b2c3d4");
        assert!(spec.services.is_none());
    }

    #[test]
    fn service_without_cross_refs() {
        let yaml = r#"
services:
  standalone:
    image: nginx
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_services(&mut spec, "a1b2c3d4");
        let services = spec.services.unwrap();
        assert!(services.contains_key("standalone-a1b2c3d4"));
        assert_eq!(services.len(), 1);
    }
}
