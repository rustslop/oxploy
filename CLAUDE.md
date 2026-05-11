# CLAUDE.md

This file provides guidance to the agent runtime (Claude Code, Hermes Agent, or any other) when working with code in this repository.

## Runtime — Hermes Agent + ZAI Provider

This project is operated by **Hermes Agent** with the **ZAI (z.ai) provider**:

- **Main model:** `glm-5.1`
- **Delegation model:** `GLM-5-Turbo`
- **Endpoint:** `https://api.z.ai/api/coding/paas/v4` (OpenAI-compatible)
- **Hermes config:** `hermes.md` (repo root)
- **Tool reference:** `docs/runtime-hermes.md`

**Important:** ZAI's *platform-side* tools on bigmodel.cn (`web_search`, `web_read`, `image_vision`, `code_interpreter`, `drawing`) are **not reachable** through this integration. Use the Hermes-native equivalents instead:

| Need | Hermes-native tool |
|---|---|
| Web search | `web_search` |
| Read a static URL | `web_extract` |
| Drive a live web page (SPA, auth flows, screenshots) | `browser_navigate` + `browser_snapshot` + other `browser_*` |
| Analyze an image | `vision_analyze` (or `browser_vision` for one-shot viewport) |
| Run a Python snippet with repo file access | `execute_code` |
| Edit a file | `read_file` + `patch` (or `write_file` for new files) |
| Find a symbol or string | `search_files` |
| Run cargo / bun / pnpm | `terminal` (foreground or background) |
| Parallel work across independent areas | `delegate_task` (max 3 concurrent, depth 1, 600 s, 50 iters) |

When delegating, brief subagents thoroughly — they have **no memory of the conversation**. State the goal, the relevant files, the constraints, and any prior findings explicitly. Specify `toolsets` to keep token overhead down (`["file", "terminal"]` for code, `["browser", "vision"]` for UI parity, `["web"]` for research).

Full delegation rules and the per-tool catalog: `docs/runtime-hermes.md`.

## Implementation Status

**Pre-implementation.** `core/` is a Hello-world Rust binary; `admin/` is a default Flutter scaffold awaiting full deletion + replacement; `dokploy/` is the vendored upstream (Dokploy TS/Node) used as the 1:1 reference implementation.

The canonical references — every one of these files is required reading before changing anything — live under `docs/`:

- `docs/stack-decisions.md` — locked stack table + rationale (12 questions answered).
- `docs/architecture.md` — crate map + ASCII system diagram + request and deploy flow walkthroughs.
- `docs/parity-matrix.md` — every Dokploy file mapped to its planned Rust target (services, routers, schemas, builders, providers, traefik utilities, websockets, queues, CLI scripts, auxiliary apps).
- `docs/test-parity-matrix.md` — Dokploy's 48 vitest files mapped to Rust test targets, plus 10 added test categories.
- `docs/api-reference.md` — REST naming convention, 450-endpoint resource group catalog, WebSocket protocol details, RFC 9457 error format.
- `docs/rust-conventions.md` — 15 hard rules (errors, dispatch, tracing, MSRV, lints, CI gates).
- `docs/ui-parity.md` — **HARD RULE**: admin SPA must be visually 1:1 with Dokploy. Verification via Hermes `browser_navigate` + `browser_snapshot` + `vision_analyze` is mandatory for every UI change.
- `docs/runtime-hermes.md` — Hermes Agent + ZAI provider specifics, full Hermes-native tool catalog, subagent (`delegate_task`) rules.
- `docs/complete-feature-reference.md` — full feature inventory.

If a question's answer might already live in `docs/`, look there first.

## Project Overview

Oxploy is a Docker deployment platform (Rust-based alternative to Coolify/Dokploy). Single-binary backend; static SPA admin; Traefik for the reverse proxy; Postgres for state.

Components:
- `core/` — Rust workspace (planned 11 crates; see `docs/architecture.md`)
- `admin/` — Vite + Svelte 5 SPA (planned; currently still the Flutter scaffold)
- `website/` — Astro marketing site
- `docs/` — Reference docs (read first)
- `dokploy/` — Vendored Dokploy upstream (read-only reference)

## Locked Stack (from `docs/stack-decisions.md`)

| Layer | Choice |
|---|---|
| HTTP framework | Axum (tokio + tower + hyper 1) |
| ORM | SeaORM |
| Database | PostgreSQL 16+ |
| Job queue | apalis with Postgres backend (no Redis) |
| Docker client | bollard |
| Git client | git2 (libgit2) |
| Reverse proxy | Traefik (Rust generates dynamic config files) |
| Auth | Custom: argon2id + opaque session tokens + RBAC |
| 2FA | TOTP via `totp-rs`, argon2-hashed recovery codes |
| SSH client | russh + russh-sftp |
| PTY | portable-pty |
| Email | lettre (SMTP) + minijinja templates |
| OAuth/Git providers | octocrab (GitHub) + bespoke reqwest clients |
| Object storage | aws-sdk-s3 (S3/R2/MinIO compatible) |
| OpenAPI | utoipa |
| Validation | garde (server) + zod (admin) |
| Errors | thiserror per lib; anyhow at the binary edge; RFC 9457 problem+json over HTTP |
| Logging | tracing + tracing-subscriber (JSON in prod) |
| Metrics | prometheus crate, `/metrics` endpoint |
| Cron | tokio-cron-scheduler |
| ID format | ULID (Crockford base32, sortable) |
| Test framework | cargo test + rstest + insta + wiremock + testcontainers + proptest |
| Admin SPA | Vite + Svelte 5 (runes) + svelte-spa-router |
| Admin UI | shadcn-svelte + bits-ui + Tailwind v4 + @lucide/svelte |
| Admin data | TanStack Query/Form/Table for Svelte |
| Lint/format (Rust) | clippy `-D warnings` + rustfmt + cargo-deny + cargo-audit |
| Lint/format (admin) | oxlint + oxfmt |
| Package manager (admin) | bun |

## Crate Map (planned, see `docs/architecture.md`)

```
core/crates/
  oxploy-cli/             # binary entry point, clap subcommands
  oxploy-api/             # Axum routers, extractors, WebSocket handlers, utoipa
  oxploy-domain/          # pure types & logic, no I/O
  oxploy-infra/           # SeaORM, bollard, git2, ssh, fs
  oxploy-jobs/            # apalis workers (deploy, build, backup, monitor, schedule, cleanup)
  oxploy-auth/            # argon2, sessions, RBAC, TOTP, OAuth, API keys
  oxploy-providers/       # GitHub/GitLab/Gitea/Bitbucket clients
  oxploy-traefik/         # Traefik config generator + atomic file writer
  oxploy-monitoring/      # stats collector (replaces Dokploy's Go monitoring)
  oxploy-notifications/   # Discord/Slack/Telegram/Email/Gotify/ntfy/Webhook
  oxploy-templates/       # one-click app templates engine
  oxploy-test-support/    # testcontainers fixtures (dev-dep only)
```

## Planned Development Commands (post-implementation)

These do not work today. They describe the intended `just` recipes once the workspace is scaffolded.

### Top-level (from repo root)
```bash
just setup            # one-time: install sea-orm-cli, bun install, start Postgres
just dev              # core + admin + Traefik
just dev-core         # cargo run -p oxploy-cli -- serve
just dev-admin        # bun -C admin run dev
just dev-website      # bun -C website run dev
just check            # cargo clippy + fmt + admin check + admin lint
just test             # cargo nextest run --workspace + admin tests
just audit            # cargo audit + cargo deny check + cargo udeps
just migrate up       # apply migrations
just gen-openapi      # emit docs/openapi.json + admin TS client codegen
```

### Core (Rust workspace)
```bash
cd core
cargo run -p oxploy-cli -- serve
cargo nextest run --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt
sea-orm-cli migrate up
sea-orm-cli migrate generate add_xyz
```

### Admin (Vite + Svelte 5 SPA)
```bash
cd admin
bun install
bun run dev          # Vite on :5173, proxies /api and /ws to core
bun run build
bun run check        # svelte-check
bun run lint         # oxlint
bun run format       # oxfmt --write
bun run test         # vitest
bunx shadcn-svelte add button   # add a UI component
```

### Website (Astro)
```bash
cd website
bun install
bun run dev
bun run build
bun run check-types
bun run check        # oxlint + oxfmt --write
bun run deploy       # Cloudflare via Alchemy
```

## Architecture Highlights (full detail in `docs/architecture.md`)

### Build dispatch (zero-cost enum)
`oxploy-domain::build_type::BuildType` is the closed set; `oxploy-infra::build::dispatch::BuilderImpl` is the matched enum that dispatches statically (no `Box<dyn>`).

### Environment variable resolution
Three-level: `Project.env → Environment.env → Service.env`. References:
- `${{project.VAR}}` → project-level
- `${{environment.VAR}}` → environment-level
- `${{VAR}}` → self-reference

Pure resolver in `oxploy-domain::env_resolver`. Cycle detection returns `EnvResolverError::Cycle`. See `docs/complete-feature-reference.md` § 4.2.

### Deployment queue
apalis with **Postgres** backend. One deployment per server enforced via `pg_try_advisory_xact_lock(hashtext(server_id))` in `oxploy-jobs::layer::AdvisoryLockLayer`. Job kinds: `Application`, `Compose`, `ApplicationPreview`. See `docs/complete-feature-reference.md` § 2.8.

### Docker Swarm zero-downtime
`UpdateConfig { parallelism: 1, order: StartFirst, delay: 0, failure_action: Pause, monitor: 5s, max_failure_ratio: 0.0 }`. Rollback stores the full app state, not just the image tag. See `docs/complete-feature-reference.md` § 2.2–2.3.

### Traefik integration
Rust generates dynamic YAML files with atomic rename (`tempfile::NamedTempFile::persist`) to avoid Traefik reading half-written configs.
- Config dir: `/etc/dokploy/traefik/`
- Per-app file: `dynamic/{appName}.yml`
- Naming: `{appName}-router-{key}`, `{appName}-service-{key}`, `auth-{appName}`

See `docs/complete-feature-reference.md` § 15.

### Compose randomization
8-hex-char suffix applied to services/volumes/networks/configs/secrets. Exception: `dokploy-network` is never suffixed. See `docs/complete-feature-reference.md` § 5.6.

### Monitoring storage
- Free tier: rolling JSON files at `/etc/dokploy/monitoring/{appName}/` capped at 288 points (24 h @ 5 min cadence).
- Paid tier: Postgres `monitoring_samples` table partitioned by week.

See `docs/complete-feature-reference.md` § 4.3.

### WebSocket endpoints
| Endpoint | Direction |
|---|---|
| `/ws/terminal` | bidirectional (russh PTY) |
| `/ws/docker-container-logs` | server → client |
| `/ws/docker-container-terminal` | bidirectional (bollard exec) |
| `/ws/listen-deployment` | server → client |
| `/ws/listen-docker-stats-monitoring` | server → client |
| `/ws/drawer-logs` | server → client |

Auth: session cookie *or* `Sec-WebSocket-Protocol: bearer.{api_key}`. Keep-alive ping every 45 s. Frame formats in `docs/api-reference.md` § 5.

## Security Patterns (full list in `docs/rust-conventions.md`)

- Password hashing: **argon2id** (m=19456 KiB, t=2, p=1) — replaces Dokploy's bcrypt(10).
- Session cookie: `__Host-oxploy_session`, `Secure; HttpOnly; SameSite=Lax`. 32 random bytes; SHA-256 stored. 3-day expiry, 24-hour rolling refresh.
- 2FA: TOTP via `totp-rs`, recovery codes argon2-hashed.
- Path traversal validation: `oxploy-domain::DokployPath` rejects `..`, null bytes, escapes outside allowed root.
- Command injection: `tokio::process::Command::arg`/`args`; never shell concatenation.
- Rate limiting: `tower_governor` per (IP, username) on auth endpoints.
- Secrets at rest: AES-256-GCM via `aes-gcm` crate; key from `OXPLOY_DATA_KEY`.
- TLS via `rustls`, never `native-tls`/OpenSSL.

## When working on Rust code

Read `docs/rust-conventions.md` first. The 15 rules are non-negotiable in PR review:

1. `#![deny(unsafe_code)]` per crate (PTY ioctls isolated in one module).
2. `thiserror` per library, `anyhow` only in `oxploy-cli`.
3. HTTP errors via `IntoResponse` on a single `AppError` enum → RFC 9457 problem+json.
4. No `unwrap()`/`expect()` outside tests and startup.
5. `enum` dispatch over `Box<dyn>` for closed sets.
6. `&str` in args, `Cow` for "maybe owns", `bytes::Bytes` for hot byte buffers.
7. Document cancellation safety on every `select!` arm.
8. Tracing spans on every public async fn (structured fields, not interpolation).
9. SeaORM `Set`/`NotSet` discipline; explicit `db.begin()` for multi-write.
10. Migrations are append-only.
11. CI gates: clippy, fmt, nextest, deny, audit.
12. Body size limits on every route.
13. Rate-limit auth endpoints.
14. No async trait objects in hot paths.
15. ULID newtypes for every identifier; never bare `String`.

Every Rust module's `lib.rs` opens with `//! Maps to: dokploy/...` doc comments citing the upstream TS file. When adding a feature, update `docs/parity-matrix.md` to reflect the mapping.

## When working on the admin SPA

**Read `docs/ui-parity.md` before touching any `.svelte` file.** The admin SPA must be visually 1:1 with Dokploy's web UI: same layouts, same shadcn components, same component variants, same placement, same spacing, same iconography. The framework changes (Svelte 5 + TanStack instead of Next.js + tRPC), the surface does not. Every UI change must include `__visual_parity__/{page}/` screenshots produced by the browser agent + image vision MCP workflow.

Reference for component conventions: `~/os/vibekit` (a SvelteKit app that uses the same shadcn-svelte + Tailwind v4 + TanStack stack — copy the `components.json`, `.oxlintrc.json`, `.oxfmtrc.json`, and `src/lib/components/ui/` layout). We are **not** adopting SvelteKit; the SPA is plain Vite + svelte-spa-router so it can be served as static assets by the Rust core.

Reference for *what to build*: `dokploy/apps/dokploy/pages/` and `dokploy/apps/dokploy/components/`. Translate JSX to Svelte 5 runes per the table in `docs/ui-parity.md`; copy Tailwind classes verbatim.

Data layer:
- Server state: `@tanstack/svelte-query` factories under `admin/src/lib/queries/`.
- Forms: `@tanstack/svelte-form` + `zod` under `admin/src/lib/components/forms/`.
- Tables: `@tanstack/svelte-table` under `admin/src/lib/components/tables/`.

Type-safe API client: `bun run gen:api` runs `openapi-typescript docs/openapi.json -o src/lib/api/types.ts`. Drift between core and admin breaks the admin build first — by design.

Required tooling for UI work (Hermes-native, see `docs/runtime-hermes.md`):
- `terminal` (background) → run `pnpm --filter=dokploy dev` and `bun -C admin run dev` side-by-side.
- `browser_navigate` → open Dokploy and Oxploy routes.
- `browser_snapshot` → capture full-page PNGs at every viewport (`sm`, `md`, `lg`, `xl`, `2xl`).
- `browser_click` / `browser_type` / `browser_press` → reach interaction states (hover/focus/disabled/loading/empty) before snapshotting.
- `vision_analyze` → diff Dokploy vs Oxploy PNGs; output structural/variant/spacing/icon/color deltas.
- `write_file` → save artifacts under `admin/__visual_parity__/{page}/` (PNGs + `delta.md`); committed with the code.
- `delegate_task` (optional, max 3 parallel) → port multiple pages concurrently with `toolsets: ["browser", "vision", "file"]`.

## Tests

Mandatory bar: every Dokploy `__test__/**/*.test.ts` file (48 total) has a corresponding Rust test target listed in `docs/test-parity-matrix.md`. Plus 10 added test categories (proptest round-trip, insta snapshots, wiremock recordings, testcontainers e2e, RBAC matrix, etc.).

Run via `cargo nextest run --workspace`. Integration tests under `tests/` use `oxploy-test-support` for Postgres + dind testcontainers fixtures.

## Reference Files

| Purpose | Path |
|---|---|
| Locked stack rationale | `docs/stack-decisions.md` |
| System architecture | `docs/architecture.md` |
| Dokploy → Rust file map | `docs/parity-matrix.md` |
| Test → Rust test map | `docs/test-parity-matrix.md` |
| API contract | `docs/api-reference.md` |
| Rust style/convention | `docs/rust-conventions.md` |
| UI 1:1 parity rule | `docs/ui-parity.md` |
| Hermes runtime + tool catalog | `docs/runtime-hermes.md` |
| Hermes provider config | `hermes.md` (repo root) |
| Feature inventory | `docs/complete-feature-reference.md` |
| Vendored upstream (read-only) | `dokploy/` |
| Admin component reference | `~/os/vibekit` |
