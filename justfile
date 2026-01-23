# Oxploy development commands

# Run all dev servers in background
dev:
    #!/usr/bin/env bash
    bun -C website run dev &
    cd core && cargo run &
    cd admin && flutter run -d web

# Run specific components
dev-website:
    bun -C website run dev

dev-core:
    cd core && cargo run

dev-admin:
    cd admin && flutter run -d web

# Build all
build:
    bun -C website run build
    cd core && cargo build --release
    cd admin && flutter build web

# Tests
test:
    cd core && cargo test
    cd admin && flutter test

# Code quality
check:
    bun -C website run check
    cd core && cargo clippy
    cd admin && flutter analyze

fmt:
    cd core && cargo fmt
    cd admin && flutter format .
    bun -C website run check

# Deploy website to Cloudflare
deploy-website:
    bun -C website run deploy
