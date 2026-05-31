//! Maps to: dokploy/packages/server/src/utils/docker/collision.ts
//!           dokploy/packages/server/src/utils/docker/compose.ts (randomizeComposeFile)
//!
//! Infra-level compose randomization service.
//!
//! Reads compose data from the database, applies suffix randomization
//! using the domain layer, and returns the randomized YAML string.
//! Handles isolated deployment collision prevention and volume isolation.

use oxploy_domain::compose::root_network::add_app_network;
use oxploy_domain::compose::root::randomize_compose_with_suffix;
use oxploy_domain::compose::volume::apply_suffix_to_all_volumes;
use oxploy_domain::compose::{
    ComposeSpecification, parse_compose, serialize_compose,
};
use oxploy_domain::compose::randomize::generate_random_suffix;
use tracing::instrument;

use crate::error::InfraError;

/// Result of compose randomization.
#[derive(Debug, Clone)]
pub struct RandomizedCompose {
    /// The randomized YAML string.
    pub yaml: String,
    /// The suffix that was applied.
    pub suffix: String,
}

/// Randomize an isolated deployment compose file.
///
/// Reads the compose YAML from the database entity, parses it,
/// and applies randomization based on the compose configuration:
///
/// - If `isolated_deployment` is true, adds the app-name network to all services
///   (and optionally suffixes volumes if `isolated_deployments_volume` is true).
/// - If `randomize` is true, applies the full 8-hex-char suffix to all properties.
/// - Otherwise, returns the compose file unchanged.
///
/// Maps to: dokploy `randomizeIsolatedDeploymentComposeFile`
///
/// # Errors
///
/// Returns `InfraError::OperationFailed` if compose YAML parsing fails.
#[instrument(skip_all, fields(app_name = %app_name))]
pub fn randomize_isolated_compose(
    compose_file: &str,
    app_name: &str,
    suffix: Option<&str>,
    randomize: bool,
    isolated_deployment: bool,
    isolated_deployments_volume: bool,
) -> Result<RandomizedCompose, InfraError> {
    let effective_suffix = suffix
        .map(|s| s.to_string())
        .unwrap_or_else(|| app_name.to_string());

    if isolated_deployment {
        let mut spec = parse_compose(compose_file)
            .map_err(|e| InfraError::OperationFailed(e.to_string()))?;

        add_app_name_to_prevent_collision(
            &mut spec,
            &effective_suffix,
            isolated_deployments_volume,
        );

        let yaml = serialize_compose(&spec)
            .map_err(|e| InfraError::OperationFailed(e.to_string()))?;

        return Ok(RandomizedCompose {
            yaml,
            suffix: effective_suffix,
        });
    }

    if randomize {
        let actual_suffix = suffix
            .map(|s| s.to_string())
            .unwrap_or_else(generate_random_suffix);

        let yaml = randomize_compose_with_suffix(compose_file, &actual_suffix)
            .map_err(|e| InfraError::OperationFailed(e.to_string()))?;

        return Ok(RandomizedCompose {
            yaml,
            suffix: actual_suffix,
        });
    }

    // No randomization needed
    Ok(RandomizedCompose {
        yaml: compose_file.to_string(),
        suffix: String::new(),
    })
}

/// Randomize a deployable specification (already parsed).
///
/// If a suffix is provided, applies the app-name collision prevention logic.
/// Otherwise returns the spec unchanged.
///
/// Maps to: dokploy `randomizeDeployableSpecificationFile`
#[instrument(skip_all)]
pub fn randomize_deployable_spec(
    spec: &mut ComposeSpecification,
    suffix: Option<&str>,
    isolated_deployments_volume: bool,
) {
    let Some(suffix) = suffix else {
        return;
    };
    if suffix.is_empty() {
        return;
    }
    add_app_name_to_prevent_collision(spec, suffix, isolated_deployments_volume);
}

/// Apply full suffix randomization to a compose specification.
///
/// Applies the suffix to all properties: services, volumes, networks, configs, secrets.
/// This is the full randomization used when `randomize` flag is enabled.
///
/// Maps to: dokploy `randomizeSpecificationFile` (with suffix)
#[instrument(skip_all)]
pub fn randomize_spec_with_suffix(
    spec: &mut ComposeSpecification,
    suffix: &str,
) {
    oxploy_domain::compose::apply_suffix(spec, suffix);
}

/// Add the app name as a network to prevent collision between isolated deployments.
///
/// Creates an external network named after the app and adds it to all services.
/// If `isolated_deployments_volume` is true, also applies the suffix to all volume
/// names to prevent volume name collisions.
///
/// Maps to: dokploy `addAppNameToPreventCollision`
fn add_app_name_to_prevent_collision(
    spec: &mut ComposeSpecification,
    app_name: &str,
    isolated_deployments_volume: bool,
) {
    // Add app-name network to root + all services
    add_app_network(spec, app_name);

    // Optionally isolate volumes
    if isolated_deployments_volume {
        apply_suffix_to_all_volumes(spec, app_name);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn isolated_deployment_adds_network() {
        let compose_file = r#"
services:
  web:
    image: nginx
  db:
    image: postgres
"#;
        let result = randomize_isolated_compose(
            compose_file,
            "myapp",
            None,
            false,
            true,
            false,
        )
        .unwrap();

        let spec = parse_compose(&result.yaml).unwrap();

        // Root networks should contain myapp
        let nets = spec.networks.as_ref().unwrap();
        assert!(nets.contains_key("myapp"));

        // Both services should reference myapp network
        let web = spec.services.as_ref().unwrap().get("web").unwrap();
        let web_nets = web.networks.as_ref().unwrap();
        if let serde_yaml::Value::Sequence(arr) = web_nets {
            assert!(arr.contains(&serde_yaml::Value::String("myapp".into())));
        } else {
            panic!("expected sequence");
        }

        assert_eq!(result.suffix, "myapp");
    }

    #[test]
    fn isolated_deployment_with_volume_isolation() {
        let compose_file = r#"
services:
  web:
    image: nginx
    volumes:
      - data:/var/lib/data
volumes:
  data:
"#;
        let result = randomize_isolated_compose(
            compose_file,
            "myapp",
            None,
            false,
            true,
            true, // isolated_deployments_volume = true
        )
        .unwrap();

        let spec = parse_compose(&result.yaml).unwrap();

        // Root volumes should be suffixed
        let vols = spec.volumes.as_ref().unwrap();
        assert!(vols.contains_key("data-myapp"));

        // Service volume reference should be updated
        let web = spec.services.as_ref().unwrap().get("web").unwrap();
        let vol_ref = web.volumes.as_ref().unwrap();
        assert_eq!(
            vol_ref[0],
            serde_yaml::Value::String("data-myapp:/var/lib/data".into())
        );
    }

    #[test]
    fn randomize_flag_applies_full_suffix() {
        let compose_file = r#"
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
        let result = randomize_isolated_compose(
            compose_file,
            "myapp",
            None,
            true,  // randomize = true
            false, // not isolated
            false,
        )
        .unwrap();

        let spec = parse_compose(&result.yaml).unwrap();

        // Services should be suffixed
        let services = spec.services.unwrap();
        assert!(services.contains_key(&format!("web-{}", result.suffix)));

        // Volumes should be suffixed
        let vols = spec.volumes.unwrap();
        assert!(vols.contains_key(&format!("data-{}", result.suffix)));

        // Networks should be suffixed
        let nets = spec.networks.unwrap();
        assert!(nets.contains_key(&format!("frontend-{}", result.suffix)));

        // Suffix should be 8 hex chars
        assert_eq!(result.suffix.len(), 8);
    }

    #[test]
    fn randomize_with_explicit_suffix() {
        let compose_file = r#"
services:
  web:
    image: nginx
"#;
        let result = randomize_isolated_compose(
            compose_file,
            "myapp",
            Some("a1b2c3d4"),
            true,
            false,
            false,
        )
        .unwrap();

        assert_eq!(result.suffix, "a1b2c3d4");
        let spec = parse_compose(&result.yaml).unwrap();
        assert!(spec.services.as_ref().unwrap().contains_key("web-a1b2c3d4"));
    }

    #[test]
    fn no_flags_returns_original() {
        let compose_file = r#"
services:
  web:
    image: nginx
"#;
        let result = randomize_isolated_compose(
            compose_file,
            "myapp",
            None,
            false,
            false,
            false,
        )
        .unwrap();

        assert_eq!(result.yaml, compose_file);
        assert!(result.suffix.is_empty());
    }

    #[test]
    fn randomize_deployable_spec_noop_without_suffix() {
        let yaml = r#"
services:
  web:
    image: nginx
"#;
        let mut spec = parse_compose(yaml).unwrap();
        randomize_deployable_spec(&mut spec, None, false);
        let services = spec.services.as_ref().unwrap();
        assert!(services.contains_key("web"));
        assert_eq!(services.len(), 1);
    }

    #[test]
    fn randomize_deployable_spec_with_suffix_adds_network() {
        let yaml = r#"
services:
  web:
    image: nginx
"#;
        let mut spec = parse_compose(yaml).unwrap();
        randomize_deployable_spec(&mut spec, Some("myapp"), false);
        let nets = spec.networks.as_ref().unwrap();
        assert!(nets.contains_key("myapp"));
    }

    #[test]
    fn randomize_deployable_spec_with_suffix_and_volume_isolation() {
        let yaml = r#"
services:
  web:
    image: nginx
    volumes:
      - data:/var/lib/data
volumes:
  data:
"#;
        let mut spec = parse_compose(yaml).unwrap();
        randomize_deployable_spec(&mut spec, Some("myapp"), true);

        let vols = spec.volumes.as_ref().unwrap();
        assert!(vols.contains_key("data-myapp"));
    }

    #[test]
    fn randomize_spec_with_suffix_full_randomization() {
        let yaml = r#"
services:
  web:
    image: nginx
    depends_on:
      - db
    volumes:
      - data:/var/lib/data
    networks:
      - frontend
    secrets:
      - db_password
    configs:
      - app_config
  db:
    image: postgres
volumes:
  data:
networks:
  frontend:
secrets:
  db_password:
    file: ./secret.txt
configs:
  app_config:
    file: ./config.json
"#;
        let mut spec = parse_compose(yaml).unwrap();
        randomize_spec_with_suffix(&mut spec, "testhash");

        let services = spec.services.as_ref().unwrap();
        assert!(services.contains_key("web-testhash"));
        assert!(services.contains_key("db-testhash"));

        let vols = spec.volumes.as_ref().unwrap();
        assert!(vols.contains_key("data-testhash"));

        let nets = spec.networks.as_ref().unwrap();
        assert!(nets.contains_key("frontend-testhash"));

        let secrets = spec.secrets.as_ref().unwrap();
        assert!(secrets.contains_key("db_password-testhash"));

        let configs = spec.configs.as_ref().unwrap();
        assert!(configs.contains_key("app_config-testhash"));
    }

    // -----------------------------------------------------------------------
    // Parity tests: mirror Dokploy compose.test.ts scenarios
    // -----------------------------------------------------------------------

    #[test]
    fn full_randomization_parity_compose_file_1() {
        let compose_file = r#"
version: "3.8"

services:
  web:
    image: nginx:latest
    container_name: web_container
    depends_on:
      - app
    networks:
      - frontend
    volumes_from:
      - data
    links:
      - db
    extends:
      service: base_service
    configs:
      - source: web_config

  app:
    image: node:14
    networks:
      - backend
      - frontend

  db:
    image: postgres:13
    networks:
      - backend

  data:
    image: busybox
    volumes:
      - /data

  base_service:
    image: base:latest

networks:
  frontend:
    driver: bridge
  backend:
    driver: bridge

volumes:
  web_data:
    driver: local

configs:
  web_config:
    file: ./web_config.yml

secrets:
  db_password:
    file: ./db_password.txt
"#;
        let result = randomize_isolated_compose(
            compose_file,
            "myapp",
            Some("testhash"),
            true,
            false,
            false,
        )
        .unwrap();

        let spec = parse_compose(&result.yaml).unwrap();

        // Services
        let services = spec.services.as_ref().unwrap();
        assert!(services.contains_key("web-testhash"));
        assert!(services.contains_key("app-testhash"));
        assert!(services.contains_key("db-testhash"));
        assert!(services.contains_key("data-testhash"));
        assert!(services.contains_key("base_service-testhash"));
        assert!(!services.contains_key("web"));
        assert!(!services.contains_key("app"));

        // Service cross-references
        let web = services.get("web-testhash").unwrap();
        assert_eq!(
            web.container_name.as_deref(),
            Some("web_container-testhash")
        );

        // depends_on
        if let serde_yaml::Value::Sequence(deps) = web.depends_on.as_ref().unwrap() {
            assert_eq!(deps[0], serde_yaml::Value::String("app-testhash".into()));
        }

        // networks
        if let serde_yaml::Value::Sequence(nets) = web.networks.as_ref().unwrap() {
            assert!(nets.contains(&serde_yaml::Value::String("frontend-testhash".into())));
        }

        // volumes_from
        let vf = web.volumes_from.as_ref().unwrap();
        assert_eq!(vf[0], "data-testhash");

        // links
        let links = web.links.as_ref().unwrap();
        assert_eq!(links[0], "db-testhash");

        // extends
        if let serde_yaml::Value::Mapping(map) = web.extends.as_ref().unwrap() {
            assert_eq!(
                map.get(&serde_yaml::Value::String("service".into())),
                Some(&serde_yaml::Value::String("base_service-testhash".into()))
            );
        }

        // configs
        if let serde_yaml::Value::Sequence(cfgs) = web.configs.as_ref().unwrap() {
            if let serde_yaml::Value::Mapping(map) = &cfgs[0] {
                assert_eq!(
                    map.get(serde_yaml::Value::String("source".into())),
                    Some(&serde_yaml::Value::String("web_config-testhash".into()))
                );
            }
        }

        // Root networks
        let nets = spec.networks.as_ref().unwrap();
        assert!(nets.contains_key("frontend-testhash"));
        assert!(nets.contains_key("backend-testhash"));

        // Root volumes
        let vols = spec.volumes.as_ref().unwrap();
        assert!(vols.contains_key("web_data-testhash"));

        // Root configs
        let configs = spec.configs.as_ref().unwrap();
        assert!(configs.contains_key("web_config-testhash"));

        // Root secrets
        let secrets = spec.secrets.as_ref().unwrap();
        assert!(secrets.contains_key("db_password-testhash"));
    }

    #[test]
    fn dokploy_network_preserved_during_randomization() {
        let compose_file = r#"
services:
  app:
    image: myapp:latest
    networks:
      frontend:
        aliases:
          - app
      backend:
      dokploy-network:

  worker:
    image: worker:latest
    networks:
      - backend
      - dokploy-network

networks:
  frontend:
    driver: bridge
    attachable: true
  backend:
    driver: bridge
    driver_opts:
      com.docker.network.bridge.enable_icc: "true"
  dokploy-network:
    driver: bridge
"#;
        let result = randomize_isolated_compose(
            compose_file,
            "myapp",
            Some("testhash"),
            true,
            false,
            false,
        )
        .unwrap();

        let spec = parse_compose(&result.yaml).unwrap();

        // dokploy-network must never be suffixed
        let nets = spec.networks.as_ref().unwrap();
        assert!(nets.contains_key("dokploy-network"));
        assert!(!nets.contains_key("dokploy-network-testhash"));
        assert!(nets.contains_key("frontend-testhash"));
        assert!(nets.contains_key("backend-testhash"));

        // Service network references
        let app = spec.services.as_ref().unwrap().get("app-testhash").unwrap();
        if let serde_yaml::Value::Mapping(map) = app.networks.as_ref().unwrap() {
            assert!(map.contains_key(&serde_yaml::Value::String("dokploy-network".into())));
            assert!(map.contains_key(&serde_yaml::Value::String("frontend-testhash".into())));
            assert!(map.contains_key(&serde_yaml::Value::String("backend-testhash".into())));
        }

        let worker = spec.services.as_ref().unwrap().get("worker-testhash").unwrap();
        if let serde_yaml::Value::Sequence(arr) = worker.networks.as_ref().unwrap() {
            assert!(arr.contains(&serde_yaml::Value::String("dokploy-network".into())));
            assert!(arr.contains(&serde_yaml::Value::String("backend-testhash".into())));
        }
    }

    #[test]
    fn plausible_compose_randomization_parity() {
        let compose_file = r#"
version: "3.8"

services:
  plausible_db:
    image: postgres:16-alpine
    restart: always
    volumes:
      - db-data:/var/lib/postgresql/data
    environment:
      - POSTGRES_PASSWORD=postgres

  plausible_events_db:
    image: clickhouse/clickhouse-server:24.3.3.102-alpine
    restart: always
    volumes:
      - event-data:/var/lib/clickhouse
      - event-logs:/var/log/clickhouse-server
      - ./clickhouse/clickhouse-config.xml:/etc/clickhouse-server/config.d/logging.xml:ro
      - ./clickhouse/clickhouse-user-config.xml:/etc/clickhouse-server/users.d/logging.xml:ro
    ulimits:
      nofile:
        soft: 262144
        hard: 262144

  plausible:
    image: ghcr.io/plausible/community-edition:v2.1.0
    restart: always
    command: sh -c "sleep 10 && /entrypoint.sh db createdb && /entrypoint.sh db migrate && /entrypoint.sh run"
    depends_on:
      - plausible_db
      - plausible_events_db
    ports:
      - 127.0.0.1:8000:8000
    env_file:
      - plausible-conf.env

volumes:
  db-data:
    driver: local
  event-data:
    driver: local
  event-logs:
    driver: local
"#;
        let result = randomize_isolated_compose(
            compose_file,
            "myapp",
            Some("testhash"),
            true,
            false,
            false,
        )
        .unwrap();

        let spec = parse_compose(&result.yaml).unwrap();

        // Services suffixed
        let services = spec.services.as_ref().unwrap();
        assert!(services.contains_key("plausible_db-testhash"));
        assert!(services.contains_key("plausible_events_db-testhash"));
        assert!(services.contains_key("plausible-testhash"));

        // Volumes in services suffixed
        let db = services.get("plausible_db-testhash").unwrap();
        let vols = db.volumes.as_ref().unwrap();
        assert_eq!(vols[0], serde_yaml::Value::String("db-data-testhash:/var/lib/postgresql/data".into()));

        let events_db = services.get("plausible_events_db-testhash").unwrap();
        let vols = events_db.volumes.as_ref().unwrap();
        assert_eq!(vols[0], serde_yaml::Value::String("event-data-testhash:/var/lib/clickhouse".into()));
        assert_eq!(vols[1], serde_yaml::Value::String("event-logs-testhash:/var/log/clickhouse-server".into()));
        // Bind mounts should be preserved
        assert_eq!(
            vols[2],
            serde_yaml::Value::String(
                "./clickhouse/clickhouse-config.xml:/etc/clickhouse-server/config.d/logging.xml:ro"
                    .into()
            )
        );

        // depends_on suffixed
        let plausible = services.get("plausible-testhash").unwrap();
        if let serde_yaml::Value::Sequence(deps) = plausible.depends_on.as_ref().unwrap() {
            assert!(deps.contains(&serde_yaml::Value::String("plausible_db-testhash".into())));
            assert!(deps.contains(&serde_yaml::Value::String("plausible_events_db-testhash".into())));
        }

        // Root volumes suffixed
        let vols = spec.volumes.as_ref().unwrap();
        assert!(vols.contains_key("db-data-testhash"));
        assert!(vols.contains_key("event-data-testhash"));
        assert!(vols.contains_key("event-logs-testhash"));
    }

    #[test]
    fn invalid_compose_yaml_returns_error() {
        let result = randomize_isolated_compose(
            "{{invalid yaml:::",
            "myapp",
            None,
            true,
            false,
            false,
        );
        assert!(result.is_err());
    }
}
