//! Dockerfile template generation.

#![allow(clippy::needless_raw_string_hashes)]

/// Generate a Dockerfile for a Node.js application.
pub fn node_dockerfile(node_version: &str, build_cmd: &str, start_cmd: &str, port: u16) -> String {
    format!(
        r#"FROM node:{node_version}-alpine AS builder
WORKDIR /app
COPY package*.json ./
RUN npm ci
COPY . .
RUN {build_cmd}

FROM node:{node_version}-alpine
WORKDIR /app
COPY --from=builder /app ./
EXPOSE {port}
CMD [{start_cmd}]
"#
    )
}

/// Generate a Dockerfile for a Python application.
pub fn python_dockerfile(python_version: &str, port: u16) -> String {
    format!(
        r#"FROM python:{python_version}-slim
WORKDIR /app
COPY requirements.txt .
RUN pip install --no-cache-dir -r requirements.txt
COPY . .
EXPOSE {port}
CMD ["python", "app.py"]
"#
    )
}

/// Generate a Dockerfile for a Go application.
pub fn go_dockerfile(go_version: &str, port: u16) -> String {
    format!(
        r#"FROM golang:{go_version}-alpine AS builder
WORKDIR /app
COPY go.* ./
RUN go mod download
COPY . .
RUN CGO_ENABLED=0 go build -o /server .

FROM alpine:latest
COPY --from=builder /server /server
EXPOSE {port}
CMD ["/server"]
"#
    )
}

/// Generate a Dockerfile for a static site (Nginx).
pub fn static_dockerfile(port: u16) -> String {
    format!(
        r#"FROM node:20-alpine AS builder
WORKDIR /app
COPY package*.json ./
RUN npm ci
COPY . .
RUN npm run build

FROM nginx:alpine
COPY --from=builder /app/dist /usr/share/nginx/html
EXPOSE {port}
CMD ["nginx", "-g", "daemon off;"]
"#
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn node_dockerfile_contains_correct_stages() {
        let output = node_dockerfile("20", "npm run build", "node dist/index.js", 3000);
        assert!(output.contains("FROM node:20-alpine AS builder"));
        assert!(output.contains("FROM node:20-alpine"));
        assert!(output.contains("EXPOSE 3000"));
        assert!(output.contains("CMD [node dist/index.js]"));
        assert!(output.contains("RUN npm run build"));
    }

    #[test]
    fn node_dockerfile_multi_stage() {
        let output = node_dockerfile("18", "npm run build", "npm start", 8080);
        assert!(output.contains("AS builder"));
        assert!(output.contains("--from=builder"));
    }

    #[test]
    fn python_dockerfile_correct() {
        let output = python_dockerfile("3.12-slim", 5000);
        assert!(output.contains("FROM python:3.12-slim"));
        assert!(output.contains("EXPOSE 5000"));
        assert!(output.contains("CMD [\"python\", \"app.py\"]"));
        assert!(output.contains("requirements.txt"));
    }

    #[test]
    fn go_dockerfile_correct() {
        let output = go_dockerfile("1.22", 8080);
        assert!(output.contains("FROM golang:1.22-alpine AS builder"));
        assert!(output.contains("CGO_ENABLED=0"));
        assert!(output.contains("FROM alpine:latest"));
        assert!(output.contains("COPY --from=builder /server /server"));
        assert!(output.contains("EXPOSE 8080"));
        assert!(output.contains("CMD [\"/server\"]"));
    }

    #[test]
    fn static_dockerfile_correct() {
        let output = static_dockerfile(80);
        assert!(output.contains("FROM node:20-alpine AS builder"));
        assert!(output.contains("npm run build"));
        assert!(output.contains("FROM nginx:alpine"));
        assert!(output.contains("/usr/share/nginx/html"));
        assert!(output.contains("EXPOSE 80"));
    }

    #[test]
    fn node_dockerfile_custom_version() {
        let output = node_dockerfile("22", "echo build", "echo start", 4000);
        assert!(output.contains("FROM node:22-alpine"));
        assert!(output.contains("RUN echo build"));
        assert!(output.contains("CMD [echo start]"));
    }

    #[test]
    fn python_dockerfile_version_variants() {
        let v310 = python_dockerfile("3.10", 8000);
        assert!(v310.contains("FROM python:3.10"));
        let v39 = python_dockerfile("3.9", 9000);
        assert!(v39.contains("FROM python:3.9"));
    }

    #[test]
    fn go_dockerfile_cgo_disabled() {
        let output = go_dockerfile("1.21", 3000);
        assert!(output.contains("CGO_ENABLED=0"));
    }
}
