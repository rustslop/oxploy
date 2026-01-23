# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

Oxploy is a Docker deployment platform (Rust-based alternative to Coolify/Dokploy) with multi-platform components:
- `core/` - Rust backend (deployment engine)
- `website/` - TypeScript/Astro marketing website
- `admin/` - Flutter admin UI (cross-platform: web + desktop + mobile)
- `docs/` - Feature reference (`docs/complete-feature-reference.md`)

## Development Commands

Use `just` commands from root (see README.md). Or use component-specific commands:

### Website (TypeScript/Astro)
```bash
cd website
bun install                    # Install dependencies
bun run dev                    # Start all apps
bun run dev:web                # Start web only
bun run build                  # Build all
bun run check-types            # Type check
bun run check                  # oxlint + oxfmt --write
bun run deploy                 # Deploy to Cloudflare (Alchemy)
bun run destroy                # Destroy Cloudflare deployment
```

### Core (Rust)
```bash
cd core
cargo build                    # Build
cargo test                     # Run tests
cargo run                      # Run
cargo clippy                   # Lint
cargo fmt                      # Format
```

### Admin (Flutter)
```bash
cd admin
flutter pub get                # Install dependencies
flutter run                    # Run app
flutter build apk              # Build Android
flutter build ios              # Build iOS
```

## Architecture

### Build System Dispatch Pattern
Build types: Nixpacks, Railpack, Dockerfile, Buildpacks, Static. See `docs/complete-feature-reference.md:1-72`.

### Environment Variable Resolution
```
Project.env → Environment.env → Service.env
```
References: `${{project.VAR}}`, `${{environment.VAR}}`, `${{VAR}}` (self-ref). See `docs/complete-feature-reference.md:225-236`.

### Deployment Queue
BullMQ + Redis for job queuing. Job types: `application`, `compose`, `application-preview`. One deployment per server to prevent conflicts. See `docs/complete-feature-reference.md:139-146`.

### Docker Swarm Configuration
Zero-downtime deployments via `UpdateConfig` with `Order: "start-first"`. Rollback stores full context (image tag + application state). See `docs/complete-feature-reference.md:82-102`.

### Traefik Integration
Config directory: `/etc/dokploy/traefik/`
- `traefik.yml` - Main config
- `dynamic/acme.json` - Let's Encrypt certs
- `dynamic/{appName}.yml` - Per-app routing

Naming: `{appName}-router-{key}`, `{appName}-service-{key}`, `auth-{appName}`. See `docs/complete-feature-reference.md:956-1051`.

### Compose Randomization
Suffix isolation for services, volumes, networks, configs, secrets. Exception: `dokploy-network` never suffixed. See `docs/complete-feature-reference.md:409-433`.

### Monitoring Storage
- Free tier: JSON files at `/etc/dokploy/monitoring/{appName}/` (288 points retention)
- Paid tier: SQLite at `/etc/dokploy/monitoring/monitoring.db`
See `docs/complete-feature-reference.md:237-269`.

### WebSocket Endpoints
- `/terminal` - SSH terminal (bidirectional)
- `/docker-container-logs` - Container logs
- `/docker-container-terminal` - Container shell (bidirectional)
- `/listen-deployment` - Build logs
- `/listen-docker-stats-monitoring` - Metrics

Auth: API key or session cookie. See `docs/complete-feature-reference.md:348-360`.

## Security Patterns
- bcrypt password hashing (salt rounds = 10)
- Path traversal validation: no `../`, `..\\`, null bytes
- Command injection prevention: use argument arrays, not string concatenation
- Session expiry: 3 days, 24-hour update age

See `docs/complete-feature-reference.md:835-848` for password hashing, `1209-1265` for API patterns.
