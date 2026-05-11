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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn reverse_proxy_basic() {
        let output = reverse_proxy_config("localhost", 3000, "example.com");
        assert!(output.contains("listen 80;"));
        assert!(output.contains("server_name example.com;"));
        assert!(output.contains("proxy_pass http://localhost:3000;"));
    }

    #[test]
    fn reverse_proxy_headers() {
        let output = reverse_proxy_config("backend", 8080, "api.example.com");
        assert!(output.contains("proxy_set_header Host $host;"));
        assert!(output.contains("proxy_set_header X-Real-IP $remote_addr;"));
        assert!(output.contains("proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;"));
        assert!(output.contains("proxy_set_header X-Forwarded-Proto $scheme;"));
    }

    #[test]
    fn reverse_proxy_location_block() {
        let output = reverse_proxy_config("127.0.0.1", 5000, "test.com");
        assert!(output.contains("location / {"));
        assert!(output.contains("proxy_pass http://127.0.0.1:5000;"));
    }

    #[test]
    fn reverse_proxy_server_block_structure() {
        let output = reverse_proxy_config("app", 8000, "myapp.local");
        assert!(output.starts_with("server {"));
        assert!(output.trim().ends_with('}'));
    }

    #[test]
    fn reverse_proxy_empty_inputs() {
        let output = reverse_proxy_config("", 0, "");
        assert!(output.contains("proxy_pass http://:0;"));
    }

    #[test]
    fn reverse_proxy_special_characters_in_server_name() {
        let output = reverse_proxy_config("localhost", 443, "*.wildcard.example.com");
        assert!(output.contains("server_name *.wildcard.example.com;"));
    }
}
