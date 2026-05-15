# Oxploy development commands

# Run all dev servers
dev:
    #!/usr/bin/env bash
    set -m
    (cd website && bun run dev) &
    (cd core && cargo run -p oxploy-cli -- serve --no-setup) &
    cd admin && bun run dev

# Run specific components
dev-website:
    cd website && bun run dev

dev-core:
    cd core && cargo run -p oxploy-cli -- serve

dev-admin:
    cd admin && bun run dev

# Dev with docker-compose (Postgres + Oxploy container)
dev-docker:
    docker compose -f docker-compose.dev.yml up --build

# Provision infrastructure (Docker Swarm + Traefik/Caddy + Postgres)
setup proxy="traefik":
    cd core && cargo run -p oxploy-cli -- setup --proxy {{proxy}}

# Initial admin setup
setup-admin:
    cd core && cargo run -p oxploy-cli -- setup-admin

# Install all dependencies
install:
    cd admin && bun install
    cd website && bun install

# Build all
build: build-admin build-core build-website

build-admin:
    cd admin && bun run build

build-core:
    cd core && cargo build --release

build-website:
    cd website && bun run build

# Tests
test: test-core test-admin

test-core:
    cd core && cargo test --workspace

test-admin:
    cd admin && bun run test

# Code quality
check:
    cd core && cargo clippy --workspace --all-targets -- -D warnings
    cd core && cargo fmt --check
    cd admin && bun run check

fmt:
    cd core && cargo fmt

# Database migrations
mup:
    cd core && sea-orm-cli migrate up

mdown:
    cd core && sea-orm-cli migrate down

# Deploy website to Cloudflare
deploy-website:
    cd website && bun run deploy
