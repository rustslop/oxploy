//! Docker Compose template generation.

#![allow(clippy::uninlined_format_args)]

/// Generate a docker-compose.yml for a service with Traefik labels.
pub fn traefik_service_compose(
    service_name: &str,
    image: &str,
    domain: &str,
    port: u16,
    env_vars: &[(String, String)],
) -> String {
    let env_lines: Vec<String> = env_vars
        .iter()
        .map(|(k, v)| format!("      - {k}={v}"))
        .collect();
    let env_block = if env_lines.is_empty() {
        String::new()
    } else {
        format!("    environment:\n{}", env_lines.join("\n"))
    };

    format!(
        r#"version: "3.8"
services:
  {service_name}:
    image: {image}
    restart: unless-stopped
    labels:
      - "traefik.enable=true"
      - "traefik.http.routers.{service_name}.rule=Host(`{domain}`)"
      - "traefik.http.routers.{service_name}.entrypoints=websecure"
      - "traefik.http.routers.{service_name}.tls=true"
      - "traefik.http.services.{service_name}.loadbalancer.server.port={port}"
{env_block}
    networks:
      - traefik-public

networks:
  traefik-public:
    external: true
"#
    )
}
