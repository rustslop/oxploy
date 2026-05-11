//! Nginx configuration templates.

#![allow(clippy::needless_raw_string_hashes)]

/// Generate an nginx reverse proxy configuration.
pub fn reverse_proxy_config(upstream_host: &str, upstream_port: u16, server_name: &str) -> String {
    format!(
        r#"server {{
    listen 80;
    server_name {server_name};

    location / {{
        proxy_pass http://{upstream_host}:{upstream_port};
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
    }}
}}
"#
    )
}
