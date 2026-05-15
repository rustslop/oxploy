# ── Stage 1: Build admin SPA ───────────────────────────────────────────
FROM node:22-slim AS admin-builder

WORKDIR /build

# Install bun
RUN npm install -g bun@latest

# Copy admin package files first (cache layer)
COPY admin/package.json admin/bun.lock* ./

# Install dependencies
RUN bun install --frozen-lockfile || bun install

# Copy admin source
COPY admin/ ./

# Build the SPA
RUN bun run build

# ── Stage 2: Build Rust backend ────────────────────────────────────────
FROM rust:1.88-bookworm AS builder

WORKDIR /build

COPY core/Cargo.toml core/Cargo.lock ./

COPY core/crates/oxploy-cli/Cargo.toml crates/oxploy-cli/Cargo.toml
COPY core/crates/oxploy-api/Cargo.toml crates/oxploy-api/Cargo.toml
COPY core/crates/oxploy-domain/Cargo.toml crates/oxploy-domain/Cargo.toml
COPY core/crates/oxploy-infra/Cargo.toml crates/oxploy-infra/Cargo.toml
COPY core/crates/oxploy-auth/Cargo.toml crates/oxploy-auth/Cargo.toml
COPY core/crates/oxploy-jobs/Cargo.toml crates/oxploy-jobs/Cargo.toml
COPY core/crates/oxploy-providers/Cargo.toml crates/oxploy-providers/Cargo.toml
COPY core/crates/oxploy-proxy/Cargo.toml crates/oxploy-proxy/Cargo.toml
COPY core/crates/oxploy-traefik/Cargo.toml crates/oxploy-traefik/Cargo.toml
COPY core/crates/oxploy-caddy/Cargo.toml crates/oxploy-caddy/Cargo.toml
COPY core/crates/oxploy-monitoring/Cargo.toml crates/oxploy-monitoring/Cargo.toml
COPY core/crates/oxploy-notifications/Cargo.toml crates/oxploy-notifications/Cargo.toml
COPY core/crates/oxploy-templates/Cargo.toml crates/oxploy-templates/Cargo.toml
COPY core/crates/oxploy-test-support/Cargo.toml crates/oxploy-test-support/Cargo.toml

# Create dummy source files for dependency caching
RUN mkdir -p crates/oxploy-cli/src && echo "fn main() {}" > crates/oxploy-cli/src/main.rs && \
    mkdir -p crates/oxploy-api/src && touch crates/oxploy-api/src/lib.rs && \
    mkdir -p crates/oxploy-domain/src && touch crates/oxploy-domain/src/lib.rs && \
    mkdir -p crates/oxploy-infra/src && touch crates/oxploy-infra/src/lib.rs && \
    mkdir -p crates/oxploy-auth/src && touch crates/oxploy-auth/src/lib.rs && \
    mkdir -p crates/oxploy-jobs/src && touch crates/oxploy-jobs/src/lib.rs && \
    mkdir -p crates/oxploy-providers/src && touch crates/oxploy-providers/src/lib.rs && \
    mkdir -p crates/oxploy-proxy/src && touch crates/oxploy-proxy/src/lib.rs && \
    mkdir -p crates/oxploy-traefik/src && touch crates/oxploy-traefik/src/lib.rs && \
    mkdir -p crates/oxploy-caddy/src && touch crates/oxploy-caddy/src/lib.rs && \
    mkdir -p crates/oxploy-monitoring/src && touch crates/oxploy-monitoring/src/lib.rs && \
    mkdir -p crates/oxploy-notifications/src && touch crates/oxploy-notifications/src/lib.rs && \
    mkdir -p crates/oxploy-templates/src && touch crates/oxploy-templates/src/lib.rs && \
    mkdir -p crates/oxploy-test-support/src && touch crates/oxploy-test-support/src/lib.rs

RUN cargo build --release -p oxploy-cli 2>/dev/null || true

# Copy real source code
COPY core/crates/ crates/

# Touch all source files to invalidate cargo's fingerprint cache
RUN find crates/ -name '*.rs' -exec touch {} +

RUN cargo build --release -p oxploy-cli

# ── Stage 3: Runtime ───────────────────────────────────────────────────
FROM debian:bookworm-slim

LABEL org.opencontainers.image.title="Oxploy" \
      org.opencontainers.image.description="Docker deployment platform" \
      org.opencontainers.image.source="https://github.com/hmziqrs/oxploy"

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /build/target/release/oxploy /usr/local/bin/oxploy
COPY core/entrypoint.sh /usr/local/bin/entrypoint.sh
RUN chmod +x /usr/local/bin/entrypoint.sh
COPY --from=admin-builder /build/dist /usr/local/share/oxploy/admin

RUN mkdir -p /var/lib/oxploy /etc/oxploy/traefik/dynamic /etc/oxploy/caddy/sites

EXPOSE 3000

ENTRYPOINT ["entrypoint.sh"]
