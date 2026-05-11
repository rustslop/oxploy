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
