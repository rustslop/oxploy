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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn basic_compose_generation() {
        let output = traefik_service_compose(
            "myapp",
            "nginx:latest",
            "example.com",
            80,
            &[],
        );
        assert!(output.contains("version: \"3.8\""));
        assert!(output.contains("myapp:"));
        assert!(output.contains("image: nginx:latest"));
        assert!(output.contains("Host(`example.com`)"));
        assert!(output.contains("port=80"));
        assert!(output.contains("traefik-public:"));
    }

    #[test]
    fn compose_with_env_vars() {
        let env_vars = vec![
            ("DATABASE_URL".to_owned(), "postgres://localhost:5432/db".to_owned()),
            ("API_KEY".to_owned(), "secret123".to_owned()),
        ];
        let output = traefik_service_compose("myapp", "node:20", "app.example.com", 3000, &env_vars);
        assert!(output.contains("environment:"));
        assert!(output.contains("DATABASE_URL=postgres://localhost:5432/db"));
        assert!(output.contains("API_KEY=secret123"));
    }

    #[test]
    fn compose_without_env_vars_has_no_environment_block() {
        let output = traefik_service_compose("myapp", "nginx:alpine", "test.com", 8080, &[]);
        assert!(!output.contains("environment:"));
    }

    #[test]
    fn compose_traefik_labels_correct() {
        let output = traefik_service_compose("web", "nginx:latest", "web.example.com", 443, &[]);
        assert!(output.contains("traefik.enable=true"));
        assert!(output.contains("traefik.http.routers.web.rule=Host(`web.example.com`)"));
        assert!(output.contains("entrypoints=websecure"));
        assert!(output.contains("tls=true"));
        assert!(output.contains("loadbalancer.server.port=443"));
    }

    #[test]
    fn compose_service_name_used_consistently() {
        let output = traefik_service_compose("api-svc", "myimage:1.0", "api.test.com", 5000, &[]);
        let count = output.matches("api-svc").count();
        // Service name appears in: service key, 5 label references
        assert!(count >= 5);
    }

    #[test]
    fn compose_empty_strings() {
        let output = traefik_service_compose("", "", "", 0, &[]);
        assert!(output.contains("version: \"3.8\""));
        assert!(output.contains(':'));
    }

    #[test]
    fn compose_special_characters_in_env_values() {
        let env_vars = vec![
            ("PASSWORD".to_owned(), "p@ss=w0rd&special!".to_owned()),
            ("URL".to_owned(), "https://example.com/path?a=1&b=2".to_owned()),
        ];
        let output = traefik_service_compose("app", "image:1", "test.com", 80, &env_vars);
        assert!(output.contains("PASSWORD=p@ss=w0rd&special!"));
        assert!(output.contains("URL=https://example.com/path?a=1&b=2"));
    }
}
