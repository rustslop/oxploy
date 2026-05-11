# Oxploy

A Rust-based Docker deployment platform (alternative to Coolify / Dokploy). Single Rust binary backend (Axum + SeaORM + apalis + bollard + git2 + russh), Svelte 5 SPA admin (shadcn-svelte + TanStack Query/Form/Table), Traefik for the reverse proxy, PostgreSQL for state.

> **Status — pre-implementation.** `core/` is a `Hello, world!` Rust binary and `admin/` is a default Flutter scaffold awaiting deletion. The Dokploy upstream (vendored at `dokploy/`) is the 1:1 reference implementation. The plan, locked stack, and full crate/test mapping live under `docs/` — start there before writing code.

> **Runtime.** This project is operated by **Hermes Agent** with the **ZAI (z.ai) provider** (main model `glm-5.1`, delegation `GLM-5-Turbo`, OpenAI-compatible endpoint `https://api.z.ai/api/coding/paas/v4`). ZAI's bigmodel.cn platform tools are *not* reachable through this integration — use the Hermes-native equivalents. See `hermes.md` (config) and `docs/runtime-hermes.md` (tool catalog + delegation rules).

## Structure

| Path | Purpose | State |
|---|---|---|
| `core/` | Rust workspace: API, workers, scheduler, monitoring (planned 11 crates) | Stub — see `docs/architecture.md` |
| `admin/` | Vite + Svelte 5 SPA (planned) | Flutter scaffold — to be replaced |
| `website/` | Public marketing site (Astro, TypeScript) | Active |
| `docs/` | Reference docs (this is your starting point) | Active |
| `dokploy/` | Vendored upstream (Dokploy TS/Node) — read-only reference | Active |
| `hermes.md` | Hermes Agent + ZAI provider config (root file) | Active |

## Documentation map

Every doc serves a different question. Read in this order if new to the project:

1. **`docs/stack-decisions.md`** — locked technology choices and the reasoning. Answers "why X not Y" before you ask.
2. **`docs/architecture.md`** — high-level diagram, crate responsibilities, request and deploy flow walkthroughs.
3. **`docs/parity-matrix.md`** — every Dokploy file (services, routers, schemas, builders, providers, traefik utilities, websockets, queues) mapped to its planned Rust target.
4. **`docs/test-parity-matrix.md`** — every one of Dokploy's 48 vitest files mapped to a Rust test target, plus 10 added test categories.
5. **`docs/api-reference.md`** — REST conventions, resource group catalog (450 endpoints across 43 groups), WebSocket protocol details, error format.
6. **`docs/rust-conventions.md`** — 15 hard rules for Rust code (errors, dispatch, tracing, MSRV, CI gates, lints).
7. **`docs/ui-parity.md`** — hard rule that the admin SPA is visually 1:1 with Dokploy. Verification via Hermes `browser_navigate` + `browser_snapshot` + `vision_analyze`.
8. **`docs/runtime-hermes.md`** — Hermes Agent + ZAI provider tool catalog, ZAI-platform → Hermes-native tool map, `delegate_task` rules.
9. **`docs/complete-feature-reference.md`** — exhaustive feature inventory tied back to Dokploy file paths and Rust targets.

## Planned Quick Start (post-implementation)

These are the *intended* commands once `core/` and `admin/` are scaffolded. They will not work today.

```bash
# One-time
just setup            # install sea-orm-cli, bun -C admin install, start Postgres via docker compose

# Day-to-day
just dev              # run core (Axum) + admin (Vite) + Traefik together
just dev-core         # cargo run -p oxploy-cli -- serve
just dev-admin        # bun -C admin run dev
just dev-website      # bun -C website run dev

# Verify
just check            # cargo clippy + cargo fmt --check + bun -C admin run check + bun -C admin run lint
just test             # cargo nextest run --workspace + bun -C admin run test
just audit            # cargo audit + cargo deny check + cargo udeps

# Schema
just migrate up                     # apply pending migrations
just migrate generate add_xyz       # scaffold a new migration
just migrate fresh                  # drop + recreate (dev only)

# Build
just build            # cargo build --release --workspace + bun -C admin run build

# Generate API contract (OpenAPI from utoipa) and admin TS client
just gen-openapi
```

## Prerequisites (for the planned implementation)

- [Rust 1.85+](https://rustup.rs/) (edition 2024; pinned via `core/rust-toolchain.toml` once the workspace exists)
- [Bun](https://bun.sh/) (for the admin SPA)
- [Docker 24+](https://docs.docker.com/engine/install/) and Docker Swarm enabled (`docker swarm init`)
- [PostgreSQL 16+](https://www.postgresql.org/download/) (or use the `docker compose` Postgres in `just setup`)
- [Traefik 3+](https://doc.traefik.io/traefik/) (auto-installed by `oxploy setup` on a target server)

Flutter is **not** a prerequisite — the Flutter scaffold currently in `admin/` is being replaced.

## Reference: vendored Dokploy

`dokploy/` is the upstream Dokploy source, vendored for offline reference. Every Rust module documented in `docs/parity-matrix.md` cites the originating TS file there. When implementing a feature, open the Dokploy file alongside the Rust target — translation should be mechanical.

## License

TBD (placeholder; will be set when implementation begins).

## Contributing

Read `docs/rust-conventions.md` first. The 15 rules are non-negotiable for PR review. Tests are mandatory: every Dokploy `__test__/**/*.test.ts` has a corresponding Rust test target listed in `docs/test-parity-matrix.md`.
