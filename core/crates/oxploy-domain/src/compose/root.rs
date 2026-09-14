//! Maps to: dokploy/packages/server/src/utils/docker/compose.ts (randomizeComposeFile, randomizeSpecificationFile)
//!
//! Top-level compose randomization: parse, apply suffix, serialize.

#![allow(clippy::borrow_deref_ref, clippy::needless_raw_string_hashes)]

use crate::compose::randomize::generate_random_suffix;
use crate::compose::{ComposeSpecification, apply_suffix, parse_compose, serialize_compose};
use tracing::instrument;

/// Parse a compose YAML string, apply a random 8-hex suffix to all properties,
/// and return the modified YAML string.
///
/// Maps to: dokploy `randomizeComposeFile`
///
/// # Errors
///
/// Returns `DomainError::InvalidComposeYaml` if the input is not valid YAML
/// or does not conform to the compose specification.
#[instrument(skip_all)]
pub fn randomize_compose(yaml: &str) -> Result<String, crate::DomainError> {
    let suffix = generate_random_suffix();
    randomize_compose_with_suffix(yaml, &suffix)
}

/// Parse a compose YAML string, apply a given suffix to all properties,
/// and return the modified YAML string.
///
/// # Errors
///
/// Returns `DomainError::InvalidComposeYaml` if the input is not valid YAML
/// or does not conform to the compose specification.
#[instrument(skip_all)]
pub fn randomize_compose_with_suffix(
    yaml: &str,
    suffix: &str,
) -> Result<String, crate::DomainError> {
    let mut spec = parse_compose(yaml)?;
    apply_suffix(&mut spec, suffix);
    serialize_compose(&spec)
}

/// Apply randomization to an already-parsed specification.
///
/// Maps to: dokploy `randomizeSpecificationFile`
#[instrument(skip_all)]
pub fn randomize_spec(spec: &mut ComposeSpecification) {
    let suffix = generate_random_suffix();
    apply_suffix(spec, &suffix);
}

/// Apply randomization with a specific suffix to an already-parsed specification.
#[instrument(skip_all)]
pub fn randomize_spec_with_suffix(spec: &mut ComposeSpecification, suffix: &str) {
    apply_suffix(spec, suffix);
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::compose::parse_compose;

    #[test]
    fn randomize_compose_basic() {
        let yaml = r#"
services:
  web:
    image: nginx
    volumes:
      - data:/var/lib/data
    networks:
      - frontend
volumes:
  data:
networks:
  frontend:
"#;
        let result = randomize_compose_with_suffix(yaml, "a1b2c3d4").unwrap();
        let spec = parse_compose(&result).unwrap();

        let services = spec.services.unwrap();
        assert!(services.contains_key("web-a1b2c3d4"));

        let volumes = spec.volumes.unwrap();
        assert!(volumes.contains_key("data-a1b2c3d4"));

        let networks = spec.networks.unwrap();
        assert!(networks.contains_key("frontend-a1b2c3d4"));
    }

    #[test]
    fn randomize_compose_preserves_dokploy_network() {
        let yaml = r#"
services:
  web:
    image: nginx
    networks:
      - frontend
      - dokploy-network
networks:
  frontend:
  dokploy-network:
    external: true
"#;
        let result = randomize_compose_with_suffix(yaml, "a1b2c3d4").unwrap();
        let spec = parse_compose(&result).unwrap();

        let networks = spec.networks.unwrap();
        assert!(networks.contains_key("frontend-a1b2c3d4"));
        assert!(networks.contains_key(crate::compose::DOKPLOY_NETWORK));
    }

    #[test]
    fn randomize_compose_updates_cross_refs() {
        let yaml = r#"
services:
  web:
    image: nginx
    depends_on:
      - db
    volumes:
      - data:/var/lib/data
  db:
    image: postgres
volumes:
  data:
"#;
        let result = randomize_compose_with_suffix(yaml, "a1b2c3d4").unwrap();
        let spec = parse_compose(&result).unwrap();

        let web = spec.services.as_ref().unwrap().get("web-a1b2c3d4").unwrap();
        if let serde_yaml::Value::Sequence(deps) = web.depends_on.as_ref().unwrap() {
            assert_eq!(deps[0], serde_yaml::Value::String("db-a1b2c3d4".into()));
        }
        let vols = web.volumes.as_ref().unwrap();
        assert_eq!(vols[0], serde_yaml::Value::String("data-a1b2c3d4:/var/lib/data".into()));
    }

    #[test]
    fn randomize_compose_complex() {
        let yaml = r#"
services:
  plausible:
    image: plausible/analytics:v2.0
    depends_on:
      - db
      - clickhouse
    volumes:
      - data:/var/lib/plausible
    networks:
      - frontend
      - backend
    secrets:
      - secret_key_base
    configs:
      - app_config
  db:
    image: postgres:15
    volumes:
      - db_data:/var/lib/postgresql/data
  clickhouse:
    image: clickhouse/clickhouse-server:23
    volumes:
      - ch_data:/var/lib/clickhouse
volumes:
  data:
  db_data:
  ch_data:
networks:
  frontend:
  backend:
secrets:
  secret_key_base:
    file: ./secret.txt
configs:
  app_config:
    file: ./config.json
"#;
        let result = randomize_compose_with_suffix(yaml, "a1b2c3d4").unwrap();
        let spec = parse_compose(&result).unwrap();

        let services = spec.services.as_ref().unwrap();
        assert!(services.contains_key("plausible-a1b2c3d4"));
        assert!(services.contains_key("db-a1b2c3d4"));
        assert!(services.contains_key("clickhouse-a1b2c3d4"));

        let vols = spec.volumes.as_ref().unwrap();
        assert!(vols.contains_key("data-a1b2c3d4"));
        assert!(vols.contains_key("db_data-a1b2c3d4"));
        assert!(vols.contains_key("ch_data-a1b2c3d4"));

        let nets = spec.networks.as_ref().unwrap();
        assert!(nets.contains_key("frontend-a1b2c3d4"));
        assert!(nets.contains_key("backend-a1b2c3d4"));

        let secrets = spec.secrets.as_ref().unwrap();
        assert!(secrets.contains_key("secret_key_base-a1b2c3d4"));

        let configs = spec.configs.as_ref().unwrap();
        assert!(configs.contains_key("app_config-a1b2c3d4"));
    }

    #[test]
    fn randomize_generates_valid_yaml() {
        let yaml = r#"
services:
  web:
    image: nginx
"#;
        let result = randomize_compose(yaml).unwrap();
        let _: ComposeSpecification = serde_yaml::from_str(&result).unwrap();
    }
}
