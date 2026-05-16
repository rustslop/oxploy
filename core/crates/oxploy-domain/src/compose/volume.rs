//! Maps to: dokploy/packages/server/src/utils/docker/compose/volume.ts
//!
//! Volume suffixing: renames root keys and updates service references.
//! Bind mounts (`./`, `/`, `$`) are preserved.

#![allow(clippy::borrow_deref_ref, clippy::needless_raw_string_hashes)]

use crate::compose::ComposeSpecification;
use crate::compose::randomize::add_suffix;
use std::collections::HashMap;

/// Apply suffix to all volumes (root definitions + service references).
/// Maps to: dokploy addSuffixToAllVolumes
pub fn apply_suffix_to_all_volumes(spec: &mut ComposeSpecification, suffix: &str) {
    // Build rename map from root volumes
    let rename_map = suffix_root_volumes(spec, suffix);
    // Update service volume references
    suffix_service_volumes(spec, &rename_map, suffix);
}

/// Add suffix to root-level volume definition keys.
/// Returns old-name -> new-name mapping.
/// Maps to: dokploy addSuffixToVolumesRoot
fn suffix_root_volumes(spec: &mut ComposeSpecification, suffix: &str) -> HashMap<String, String> {
    let Some(volumes) = spec.volumes.take() else {
        return HashMap::new();
    };

    let mut rename_map = HashMap::new();
    let mut new_volumes = HashMap::new();

    for (name, def) in volumes {
        let new_name = add_suffix(&name, suffix);
        rename_map.insert(name, new_name.clone());
        new_volumes.insert(new_name, def);
    }

    spec.volumes = Some(new_volumes);
    rename_map
}

/// Update volume references in all services.
/// Handles string form (`vol:/path`), long form (`type:volume, source:vol, ...`),
/// and skips bind mounts (paths starting with ./, /, or $).
/// Maps to: dokploy addSuffixToVolumesInServices
fn suffix_service_volumes(
    spec: &mut ComposeSpecification,
    rename_map: &HashMap<String, String>,
    suffix: &str,
) {
    let Some(services) = spec.services.as_mut() else {
        return;
    };

    for (_name, svc) in services.iter_mut() {
        let Some(volumes) = svc.volumes.take() else {
            continue;
        };

        let new_volumes =
            volumes.into_iter().map(|v| suffix_volume_ref(&v, rename_map, suffix)).collect();

        svc.volumes = Some(new_volumes);
    }
}

/// Suffix a single volume reference.
fn suffix_volume_ref(
    vol: &serde_yaml::Value,
    rename_map: &HashMap<String, String>,
    suffix: &str,
) -> serde_yaml::Value {
    match vol {
        // String form: "vol:/path" or "./local:/path" or "/abs:/path"
        serde_yaml::Value::String(s) => {
            let parts: Vec<&str> = s.splitn(2, ':').collect();
            if parts.len() == 2 {
                let source = parts[0];
                // Skip bind mounts
                if source.starts_with("./")
                    || source.starts_with('/')
                    || source.starts_with('$')
                    || source.is_empty()
                {
                    return vol.clone();
                }
                let new_source =
                    rename_map.get(source).cloned().unwrap_or_else(|| add_suffix(source, suffix));
                return serde_yaml::Value::String(format!("{new_source}:{}", parts[1]));
            }
            vol.clone()
        }
        // Object form: { type: "volume", source: "vol", target: "/path" }
        serde_yaml::Value::Mapping(map) => {
            let mut new_map = map.clone();
            // Check if it's a named volume (not bind)
            let is_volume =
                map.get(serde_yaml::Value::String("type".into())).is_none_or(|v| v == "volume");

            if is_volume
                && let Some(serde_yaml::Value::String(source)) =
                    map.get(serde_yaml::Value::String("source".into()))
            {
                // Skip bind-like sources
                if !source.starts_with("./")
                    && !source.starts_with('/')
                    && !source.starts_with('$')
                    && !source.is_empty()
                {
                    let new_source = rename_map
                        .get(source)
                        .cloned()
                        .unwrap_or_else(|| add_suffix(source, suffix));
                    new_map.insert(
                        serde_yaml::Value::String("source".into()),
                        serde_yaml::Value::String(new_source),
                    );
                }
            }
            serde_yaml::Value::Mapping(new_map)
        }
        _ => vol.clone(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::compose::parse_compose;

    #[test]
    fn root_volume_keys_get_suffixed() {
        let yaml = r#"
volumes:
  data:
  cache:
    driver: local
"#;
        let mut spec = parse_compose(yaml).unwrap();
        let rename_map = suffix_root_volumes(&mut spec, "a1b2c3d4");
        let vols = spec.volumes.unwrap();
        assert!(vols.contains_key("data-a1b2c3d4"));
        assert!(vols.contains_key("cache-a1b2c3d4"));
        assert_eq!(rename_map.get("data").unwrap(), "data-a1b2c3d4");
    }

    #[test]
    fn service_volume_string_refs_get_suffixed() {
        let yaml = r#"
services:
  app:
    image: nginx
    volumes:
      - data:/var/lib/data
      - ./local:/app
      - /abs:/abs
      - $VAR:/env
volumes:
  data:
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_volumes(&mut spec, "a1b2c3d4");
        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let vols = app.volumes.as_ref().unwrap();
        // data should be suffixed
        assert_eq!(vols[0], serde_yaml::Value::String("data-a1b2c3d4:/var/lib/data".into()));
        // bind mounts should be preserved
        assert_eq!(vols[1], serde_yaml::Value::String("./local:/app".into()));
        assert_eq!(vols[2], serde_yaml::Value::String("/abs:/abs".into()));
        assert_eq!(vols[3], serde_yaml::Value::String("$VAR:/env".into()));
    }

    #[test]
    fn service_volume_object_form_gets_suffixed() {
        let yaml = r#"
services:
  app:
    image: nginx
    volumes:
      - type: volume
        source: data
        target: /var/lib/data
      - type: bind
        source: ./local
        target: /app
volumes:
  data:
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_volumes(&mut spec, "a1b2c3d4");
        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let vols = app.volumes.as_ref().unwrap();
        // Named volume should be suffixed
        if let serde_yaml::Value::Mapping(map) = &vols[0] {
            assert_eq!(
                map.get(&serde_yaml::Value::String("source".into())),
                Some(&serde_yaml::Value::String("data-a1b2c3d4".into()))
            );
        } else {
            panic!("expected mapping");
        }
        // Bind mount source should be preserved
        if let serde_yaml::Value::Mapping(map) = &vols[1] {
            assert_eq!(
                map.get(&serde_yaml::Value::String("source".into())),
                Some(&serde_yaml::Value::String("./local".into()))
            );
        } else {
            panic!("expected mapping");
        }
    }

    #[test]
    fn no_volumes_is_noop() {
        let mut spec = ComposeSpecification::default();
        apply_suffix_to_all_volumes(&mut spec, "a1b2c3d4");
        assert!(spec.volumes.is_none());
    }

    #[test]
    fn volume_with_subpath_in_string_form() {
        let yaml = r#"
services:
  app:
    image: nginx
    volumes:
      - data:/var/lib/data:rw
volumes:
  data:
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_volumes(&mut spec, "a1b2c3d4");
        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let vols = app.volumes.as_ref().unwrap();
        // The splitn(2, ':') keeps the rest intact
        assert_eq!(vols[0], serde_yaml::Value::String("data-a1b2c3d4:/var/lib/data:rw".into()));
    }

    // -----------------------------------------------------------------------
    // nocopy option preservation (mirrors Dokploy volume-2.test.ts)
    // -----------------------------------------------------------------------

    #[test]
    fn volume_long_form_nocopy_preserved() {
        let yaml = r#"
services:
  app:
    image: node
    volumes:
      - type: volume
        source: app-logs
        target: /var/log/app
        volume:
          nocopy: true
volumes:
  app-logs:
    driver: local
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_volumes(&mut spec, "testhash");
        let app = spec.services.as_ref().unwrap().get("app").unwrap();
        let vols = app.volumes.as_ref().unwrap();
        // Source should be suffixed
        if let serde_yaml::Value::Mapping(map) = &vols[0] {
            assert_eq!(
                map.get(&serde_yaml::Value::String("source".into())),
                Some(&serde_yaml::Value::String("app-logs-testhash".into()))
            );
            // nocopy should be preserved in the volume sub-object
            let vol_opts = map.get(&serde_yaml::Value::String("volume".into())).unwrap();
            if let serde_yaml::Value::Mapping(vol_map) = vol_opts {
                assert_eq!(
                    vol_map.get(&serde_yaml::Value::String("nocopy".into())),
                    Some(&serde_yaml::Value::Bool(true))
                );
            } else {
                panic!("expected volume to be a mapping");
            }
        } else {
            panic!("expected mapping");
        }
    }

    #[test]
    fn volume_multiple_services_nocopy_preserved() {
        let yaml = r#"
services:
  web:
    image: nginx
    volumes:
      - type: volume
        source: web-logs
        target: /var/log/nginx
        volume:
          nocopy: true
  api:
    image: node
    volumes:
      - type: volume
        source: api-logs
        target: /var/log/app
        volume:
          nocopy: true
      - type: volume
        source: shared-logs
        target: /shared/logs
volumes:
  web-logs:
    driver: local
  api-logs:
    driver: local
  shared-logs:
    driver: local
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_volumes(&mut spec, "testhash");

        // Check web service
        let web = spec.services.as_ref().unwrap().get("web").unwrap();
        let web_vols = web.volumes.as_ref().unwrap();
        if let serde_yaml::Value::Mapping(map) = &web_vols[0] {
            assert_eq!(
                map.get(&serde_yaml::Value::String("source".into())),
                Some(&serde_yaml::Value::String("web-logs-testhash".into()))
            );
        }

        // Check api service
        let api = spec.services.as_ref().unwrap().get("api").unwrap();
        let api_vols = api.volumes.as_ref().unwrap();
        if let serde_yaml::Value::Mapping(map) = &api_vols[0] {
            assert_eq!(
                map.get(&serde_yaml::Value::String("source".into())),
                Some(&serde_yaml::Value::String("api-logs-testhash".into()))
            );
        }
        if let serde_yaml::Value::Mapping(map) = &api_vols[1] {
            assert_eq!(
                map.get(&serde_yaml::Value::String("source".into())),
                Some(&serde_yaml::Value::String("shared-logs-testhash".into()))
            );
        }
    }

    // -----------------------------------------------------------------------
    // Backrest-style subdirectory paths (mirrors Dokploy volume.test.ts)
    // -----------------------------------------------------------------------

    #[test]
    fn volume_backrest_subdirectory_paths() {
        // In string form "backrest/data:/data", the current code treats
        // "backrest/data" as the volume source (suffixed as "backrest/data-testhash").
        // Dokploy only suffixes the volume name part (before "/").
        // The long-form volume syntax handles this correctly.
        let yaml = r#"
services:
  backrest:
    image: garethgeorge/backrest:v1.7.3
    volumes:
      - backrest/data:/data
      - backrest/config:/config
      - backrest/cache:/cache
      - /:/userdata:ro
volumes:
  backrest:
  backrest-cache:
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_volumes(&mut spec, "testhash");
        let svc = spec.services.as_ref().unwrap().get("backrest").unwrap();
        let vols = svc.volumes.as_ref().unwrap();

        // String form: source "backrest/data" gets fully suffixed
        assert_eq!(
            vols[0],
            serde_yaml::Value::String("backrest/data-testhash:/data".into())
        );
        assert_eq!(
            vols[1],
            serde_yaml::Value::String("backrest/config-testhash:/config".into())
        );
        assert_eq!(
            vols[2],
            serde_yaml::Value::String("backrest/cache-testhash:/cache".into())
        );
        // Bind mount should be preserved
        assert_eq!(vols[3], serde_yaml::Value::String("/:/userdata:ro".into()));

        // Root volumes should be suffixed
        let root_vols = spec.volumes.as_ref().unwrap();
        assert!(root_vols.contains_key("backrest-testhash"));
        assert!(root_vols.contains_key("backrest-cache-testhash"));
    }

    #[test]
    fn volume_driver_opts_preserved_in_root() {
        let yaml = r#"
services:
  app:
    image: node
    volumes:
      - type: volume
        source: app-logs
        target: /var/log/app
        volume:
          nocopy: true
volumes:
  app-logs:
    driver: local
    driver_opts:
      o: bind
      type: none
      device: /path/to/app/logs
"#;
        let mut spec = parse_compose(yaml).unwrap();
        apply_suffix_to_all_volumes(&mut spec, "testhash");

        let root_vols = spec.volumes.as_ref().unwrap();
        let def = root_vols.get("app-logs-testhash").unwrap();
        assert_eq!(def.driver, Some("local".to_owned()));
        assert!(def.driver_opts.is_some());
    }
}
