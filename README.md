# Oxploy

A Rust-based Docker deployment platform (alternative to Coolify/Dokploy).

## Structure

- `core/` — Rust backend (deployment engine)
- `admin/` — Flutter admin UI (cross-platform: web + desktop + mobile)
- `website/` — Public marketing site (Astro)
- `docs/` — Feature reference

## Quick Start

```bash
just dev          # Run all dev servers
just dev-core     # Run only Rust backend
just dev-website  # Run only website
just dev-admin    # Run only admin UI
```

## Development

Requires: [Rust](https://rustup.rs/), [Flutter](https://flutter.dev/docs/get-started/install), [Bun](https://bun.sh/)
