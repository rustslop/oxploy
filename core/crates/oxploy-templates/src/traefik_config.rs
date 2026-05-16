//! Traefik configuration templates.

#![allow(clippy::needless_raw_string_hashes, clippy::similar_names)]

/// Generate traefik.yml static configuration.
pub fn static_config(
    dashboard: bool,
    entrypoint_http_port: u16,
    entrypoint_https_port: u16,
) -> String {
    format!(
        r#"api:
  dashboard: {dashboard}
  insecure: false

entryPoints:
  web:
    address: ":{entrypoint_http_port}"
    http:
      redirections:
        entryPoint:
          to: websecure
          scheme: https
  websecure:
    address: ":{entrypoint_https_port}"

providers:
  docker:
    exposedbydefault: false
  file:
    filename: /etc/traefik/dynamic.yml

certificatesResolvers:
  letsencrypt:
    acme:
      email: ""
      storage: /etc/traefik/acme.json
      httpChallenge:
        entryPoint: web
"#
    )
}

/// Generate dynamic.yml for Traefik.
pub fn dynamic_config() -> String {
    r#"http:
  middlewares:
    redirect-to-https:
      redirectScheme:
        scheme: https
        permanent: true
"#
    .to_string()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn static_config_basic() {
        let output = static_config(true, 80, 443);
        assert!(output.contains("api:"));
        assert!(output.contains("dashboard: true"));
        assert!(output.contains("insecure: false"));
    }

    #[test]
    fn static_config_entrypoints() {
        let output = static_config(false, 8080, 8443);
        assert!(output.contains("address: \":8080\""));
        assert!(output.contains("address: \":8443\""));
        assert!(output.contains("entryPoints:"));
        assert!(output.contains("web:"));
        assert!(output.contains("websecure:"));
    }

    #[test]
    fn static_config_http_redirect() {
        let output = static_config(true, 80, 443);
        assert!(output.contains("to: websecure"));
        assert!(output.contains("scheme: https"));
    }

    #[test]
    fn static_config_providers() {
        let output = static_config(true, 80, 443);
        assert!(output.contains("providers:"));
        assert!(output.contains("docker:"));
        assert!(output.contains("exposedbydefault: false"));
        assert!(output.contains("file:"));
        assert!(output.contains("filename: /etc/traefik/dynamic.yml"));
    }

    #[test]
    fn static_config_letsencrypt() {
        let output = static_config(true, 80, 443);
        assert!(output.contains("certificatesResolvers:"));
        assert!(output.contains("letsencrypt:"));
        assert!(output.contains("storage: /etc/traefik/acme.json"));
        assert!(output.contains("httpChallenge:"));
        assert!(output.contains("entryPoint: web"));
    }

    #[test]
    fn static_config_dashboard_disabled() {
        let output = static_config(false, 80, 443);
        assert!(output.contains("dashboard: false"));
    }

    #[test]
    fn dynamic_config_basic() {
        let output = dynamic_config();
        assert!(output.contains("http:"));
        assert!(output.contains("middlewares:"));
        assert!(output.contains("redirect-to-https:"));
        assert!(output.contains("scheme: https"));
        assert!(output.contains("permanent: true"));
    }

    #[test]
    fn dynamic_config_redirect_middleware() {
        let output = dynamic_config();
        assert!(output.contains("redirectScheme:"));
    }

    #[test]
    fn static_config_insecure_always_false() {
        let output = static_config(true, 80, 443);
        assert!(output.contains("insecure: false"));
        assert!(!output.contains("insecure: true"));
    }

    // -----------------------------------------------------------------------
    // Custom entrypoint / port tests
    // -----------------------------------------------------------------------

    #[test]
    fn static_config_custom_http_port() {
        let output = static_config(true, 8080, 443);
        assert!(output.contains("address: \":8080\""));
        assert!(output.contains("to: websecure"));
    }

    #[test]
    fn static_config_custom_https_port() {
        let output = static_config(true, 80, 8443);
        assert!(output.contains("address: \":8443\""));
    }

    #[test]
    fn static_config_nonstandard_ports() {
        let output = static_config(false, 9080, 9443);
        assert!(output.contains("address: \":9080\""));
        assert!(output.contains("address: \":9443\""));
    }

    // -----------------------------------------------------------------------
    // Redirect middleware combined with HTTPS redirect
    // -----------------------------------------------------------------------

    #[test]
    fn dynamic_config_contains_permanent_redirect() {
        let output = dynamic_config();
        assert!(output.contains("permanent: true"));
    }

    #[test]
    fn dynamic_config_scheme_is_https() {
        let output = dynamic_config();
        assert!(output.contains("scheme: https"));
    }

    #[test]
    fn static_config_http_redirects_to_websecure() {
        let output = static_config(true, 80, 443);
        assert!(output.contains("to: websecure"));
        assert!(output.contains("scheme: https"));
    }

    #[test]
    fn static_config_http_redirection_section() {
        let output = static_config(true, 80, 443);
        assert!(output.contains("redirections:"));
        assert!(output.contains("entryPoint:"));
    }
}
