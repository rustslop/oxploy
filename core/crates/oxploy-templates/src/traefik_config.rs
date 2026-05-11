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
