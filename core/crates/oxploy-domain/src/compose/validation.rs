//! Maps to: dokploy/packages/server/src/utils/docker/compose/ (validation logic)
//!
//! Compose file validation: required fields, dependency cycle detection,
//! container_name uniqueness, and label format checks.

#![allow(clippy::borrow_deref_ref, clippy::needless_raw_string_hashes)]

use std::collections::{HashMap, HashSet};

use crate::compose::ComposeSpecification;

/// Validation error for compose files.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ValidationError {
    /// No services defined
    #[error("compose file must define at least one service")]
    NoServices,

    /// A service has no image or build
    #[error("service '{name}' must specify either 'image' or 'build'")]
    MissingImageOrBuild {
        /// Service name
        name: String,
    },

    /// Invalid service name
    #[error("invalid service name '{name}': {reason}")]
    InvalidServiceName {
        /// The invalid name
        name: String,
        /// Why it's invalid
        reason: String,
    },

    /// Circular dependency detected
    #[error("circular dependency detected among services: {cycle}")]
    CircularDependency {
        /// The cycle as "A -> B -> A"
        cycle: String,
    },

    /// Duplicate container_name
    #[error("duplicate container_name '{name}' used by services: {services}")]
    DuplicateContainerName {
        /// The duplicated container name
        name: String,
        /// Services sharing this container name
        services: String,
    },

    /// Invalid label format
    #[error("service '{service}' has invalid label '{label}': {reason}")]
    InvalidLabel {
        /// Service name
        service: String,
        /// The invalid label
        label: String,
        /// Why it's invalid
        reason: String,
    },
}

/// Validate a compose specification.
///
/// Checks: at least one service, each service has image/build/extends,
/// no circular `depends_on` chains, unique `container_name` values,
/// and valid label key format.
///
/// # Errors
///
/// Returns a `Vec<ValidationError>` if any issues are found.
pub fn validate_compose(spec: &ComposeSpecification) -> Result<(), Vec<ValidationError>> {
    let mut errors = Vec::new();

    // Must have at least one service
    let Some(services) = &spec.services else {
        return Err(vec![ValidationError::NoServices]);
    };

    if services.is_empty() {
        errors.push(ValidationError::NoServices);
    }

    let service_names: HashSet<&str> = services.keys().map(|s| s.as_str()).collect();

    for (name, svc) in services {
        // Check service name validity
        if name.is_empty() {
            errors.push(ValidationError::InvalidServiceName {
                name: name.clone(),
                reason: "service name cannot be empty".to_string(),
            });
        }

        // Service should have image or build (or extends)
        if svc.image.is_none() && svc.build.is_none() && svc.extends.is_none() {
            errors.push(ValidationError::MissingImageOrBuild {
                name: name.clone(),
            });
        }

        // Validate label keys
        if let Some(labels) = &svc.labels {
            let label_keys = extract_label_keys(labels);
            for key in &label_keys {
                if let Err(reason) = validate_label_key(key) {
                    errors.push(ValidationError::InvalidLabel {
                        service: name.clone(),
                        label: key.clone(),
                        reason,
                    });
                }
            }
        }
    }

    // Check container_name uniqueness
    errors.extend(check_container_name_uniqueness(services));

    // Check depends_on cycles
    if let Err(cycle_errors) = check_dependency_cycles(services, &service_names) {
        errors.extend(cycle_errors);
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Extract label keys from a serde_yaml::Value (map or list of strings).
fn extract_label_keys(labels: &serde_yaml::Value) -> Vec<String> {
    match labels {
        serde_yaml::Value::Mapping(map) => {
            map.keys().filter_map(|k| k.as_str().map(|s| s.to_string())).collect()
        }
        serde_yaml::Value::Sequence(seq) => {
            seq.iter()
                .filter_map(|v| {
                    v.as_str().map(|s| {
                        // "key=value" -> extract "key"
                        s.split_once('=').map(|(k, _)| k).unwrap_or(s).to_string()
                    })
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Validate a Docker label key.
///
/// Label keys must follow the Docker label key format:
/// `[namespace.]name` where each component is lowercase alphanumeric + `.`, `-`, `_`.
fn validate_label_key(key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err("label key must not be empty".into());
    }
    // Docker label keys: [ns.]name, components are [a-z0-9._-]
    for component in key.split('.') {
        if component.is_empty() {
            return Err(format!("empty component in label key '{key}'"));
        }
        if !component
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        {
            return Err(format!(
                "label key component '{component}' contains invalid characters; \
                 only lowercase alphanumeric, '_', '-' allowed"
            ));
        }
    }
    Ok(())
}

/// Check that container_name values are unique across all services.
fn check_container_name_uniqueness(
    services: &HashMap<String, crate::compose::ServiceDefinition>,
) -> Vec<ValidationError> {
    let mut errors = Vec::new();
    let mut seen: HashMap<&str, Vec<&str>> = HashMap::new();

    for (svc_name, svc) in services {
        if let Some(cn) = &svc.container_name {
            seen.entry(cn.as_str()).or_default().push(svc_name.as_str());
        }
    }

    for (cn, svc_names) in &seen {
        if svc_names.len() > 1 {
            errors.push(ValidationError::DuplicateContainerName {
                name: (*cn).to_string(),
                services: svc_names.join(", "),
            });
        }
    }

    errors
}

/// Check for circular dependencies in depends_on fields.
fn check_dependency_cycles(
    services: &HashMap<String, crate::compose::ServiceDefinition>,
    service_names: &HashSet<&str>,
) -> Result<(), Vec<ValidationError>> {
    let mut errors = Vec::new();

    // Build adjacency list: service -> [dependencies]
    let adj: HashMap<String, Vec<String>> = services
        .iter()
        .map(|(name, svc)| {
            let deps = extract_depends_on_names(&svc.depends_on, service_names);
            (name.clone(), deps)
        })
        .collect();

    // DFS cycle detection using coloring (0=white, 1=gray, 2=black)
    let mut color: HashMap<String, u8> = HashMap::new();
    let mut path: Vec<String> = Vec::new();

    for name in service_names {
        if *color.entry((*name).to_string()).or_insert(0) == 0 {
            dfs_cycle(name, &adj, &mut color, &mut path, &mut errors);
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Extract dependency service names from a depends_on field.
fn extract_depends_on_names(
    depends_on: &Option<serde_yaml::Value>,
    service_names: &HashSet<&str>,
) -> Vec<String> {
    let Some(dep) = depends_on else {
        return Vec::new();
    };
    match dep {
        serde_yaml::Value::Sequence(seq) => seq
            .iter()
            .filter_map(|v| {
                v.as_str()
                    .filter(|s| service_names.contains(s))
                    .map(|s| s.to_string())
            })
            .collect(),
        serde_yaml::Value::Mapping(map) => map
            .keys()
            .filter_map(|k| {
                k.as_str()
                    .filter(|s| service_names.contains(s))
                    .map(|s| s.to_string())
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// DFS cycle detection helper.
fn dfs_cycle(
    node: &str,
    adj: &HashMap<String, Vec<String>>,
    color: &mut HashMap<String, u8>,
    path: &mut Vec<String>,
    errors: &mut Vec<ValidationError>,
) {
    color.insert(node.to_string(), 1); // gray
    path.push(node.to_string());

    if let Some(neighbors) = adj.get(node) {
        for next in neighbors {
            let next_color = *color.entry(next.clone()).or_insert(0);
            if next_color == 1 {
                // Found cycle: extract it from path
                let cycle_start = path.iter().position(|p| p == next).unwrap_or(0);
                let cycle: Vec<&str> = path[cycle_start..].iter().map(|s| s.as_str()).collect();
                let cycle_str = cycle.join(" -> ") + " -> " + next;
                errors.push(ValidationError::CircularDependency { cycle: cycle_str });
            } else if next_color == 0 {
                dfs_cycle(next, adj, color, path, errors);
            }
        }
    }

    path.pop();
    color.insert(node.to_string(), 2); // black
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::compose::parse_compose;

    #[test]
    fn valid_compose_passes() {
        let yaml = r#"
services:
  web:
    image: nginx
"#;
        let spec = parse_compose(yaml).unwrap();
        assert!(validate_compose(&spec).is_ok());
    }

    #[test]
    fn no_services_fails() {
        let yaml = r#"
version: "3.8"
"#;
        let spec = parse_compose(yaml).unwrap();
        let result = validate_compose(&spec);
        assert!(result.is_err());
        let errors = result.unwrap_err();
        assert!(errors
            .iter()
            .any(|e| matches!(e, ValidationError::NoServices)));
    }

    #[test]
    fn missing_image_and_build_warns() {
        let yaml = r#"
services:
  broken:
    environment:
      - FOO=bar
"#;
        let spec = parse_compose(yaml).unwrap();
        let result = validate_compose(&spec);
        assert!(result.is_err());
        let errors = result.unwrap_err();
        assert!(errors.iter().any(|e| matches!(
            e,
            ValidationError::MissingImageOrBuild { .. }
        )));
    }

    #[test]
    fn extends_without_image_is_valid() {
        let yaml = r#"
services:
  web:
    extends: base
  base:
    image: nginx
"#;
        let spec = parse_compose(yaml).unwrap();
        assert!(validate_compose(&spec).is_ok());
    }

    #[test]
    fn build_without_image_is_valid() {
        let yaml = r#"
services:
  app:
    build: .
"#;
        let spec = parse_compose(yaml).unwrap();
        assert!(validate_compose(&spec).is_ok());
    }

    #[test]
    fn circular_dependency_detected() {
        let yaml = r#"
services:
  a:
    image: nginx
    depends_on:
      - b
  b:
    image: nginx
    depends_on:
      - a
"#;
        let spec = parse_compose(yaml).unwrap();
        let result = validate_compose(&spec);
        assert!(result.is_err());
        let errors = result.unwrap_err();
        assert!(errors
            .iter()
            .any(|e| matches!(e, ValidationError::CircularDependency { .. })));
    }

    #[test]
    fn three_node_cycle_detected() {
        let yaml = r#"
services:
  a:
    image: nginx
    depends_on:
      - c
  b:
    image: nginx
    depends_on:
      - a
  c:
    image: nginx
    depends_on:
      - b
"#;
        let spec = parse_compose(yaml).unwrap();
        let result = validate_compose(&spec);
        assert!(result.is_err());
        assert!(result.unwrap_err().iter().any(|e| matches!(
            e,
            ValidationError::CircularDependency { .. }
        )));
    }

    #[test]
    fn no_cycle_with_linear_deps() {
        let yaml = r#"
services:
  web:
    image: nginx
    depends_on:
      - api
  api:
    image: node
    depends_on:
      - db
  db:
    image: postgres
"#;
        let spec = parse_compose(yaml).unwrap();
        assert!(validate_compose(&spec).is_ok());
    }

    #[test]
    fn duplicate_container_name_detected() {
        let yaml = r#"
services:
  web1:
    image: nginx
    container_name: myapp
  web2:
    image: nginx
    container_name: myapp
"#;
        let spec = parse_compose(yaml).unwrap();
        let result = validate_compose(&spec);
        assert!(result.is_err());
        assert!(result.unwrap_err().iter().any(|e| matches!(
            e,
            ValidationError::DuplicateContainerName { .. }
        )));
    }

    #[test]
    fn unique_container_names_ok() {
        let yaml = r#"
services:
  web1:
    image: nginx
    container_name: web1
  web2:
    image: nginx
    container_name: web2
"#;
        let spec = parse_compose(yaml).unwrap();
        assert!(validate_compose(&spec).is_ok());
    }

    #[test]
    fn invalid_label_key_detected() {
        let yaml = r#"
services:
  web:
    image: nginx
    labels:
      "INVALID KEY": value
"#;
        let spec = parse_compose(yaml).unwrap();
        let result = validate_compose(&spec);
        assert!(result.is_err());
        assert!(result.unwrap_err().iter().any(|e| matches!(
            e,
            ValidationError::InvalidLabel { .. }
        )));
    }

    #[test]
    fn valid_labels_ok() {
        let yaml = r#"
services:
  web:
    image: nginx
    labels:
      com.example.app: myapp
      traefik.enable: "true"
"#;
        let spec = parse_compose(yaml).unwrap();
        assert!(validate_compose(&spec).is_ok());
    }
}
