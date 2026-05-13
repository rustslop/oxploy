# Oxploy development commands

# Run all dev servers in background
dev:
    #!/usr/bin/env bash
    bun -C website run dev &
    cd core && cargo run -p oxploy-cli -- serve &
    bun -C admin run dev

# Run specific components
dev-website:
    bun -C website run dev

dev-core:
    cd core && cargo run -p oxploy-cli -- serve

dev-admin:
    bun -C admin run dev

# Dev with docker-compose (Postgres + Oxploy container)
dev-docker:
    docker compose -f docker-compose.dev.yml up --build

# Provision infrastructure (Docker Swarm + Traefik/Caddy + Postgres)
setup proxy="traefik":
    cd core && cargo run -p oxploy-cli -- setup --proxy {{proxy}}

# Build all
build:
    bun -C website run build
    cd core && cargo build --release
    bun -C admin run build

# Tests
test:
    cd core && cargo nextest run --workspace
    bun -C admin run test

# Code quality
check:
    cd core && cargo clippy --workspace --all-targets -- -D warnings
    cd core && cargo fmt --check
    bun -C admin run check
    bun -C admin run lint

fmt:
    cd core && cargo fmt
    bun -C admin run format

# Deploy website to Cloudflare
deploy-website:
    bun -C website run deploy
