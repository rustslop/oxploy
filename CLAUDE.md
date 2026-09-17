# CLAUDE.md

Agent guide for working in this repository. Read this file top to bottom before changing anything.

## Project

**Oxploy** — a 1:1 Rust rewrite of [Dokploy](https://dokploy.com), a Docker deployment platform. Single-binary backend, static SPA admin, Traefik (or Caddy) reverse proxy, PostgreSQL for state. The upstream reference lives at `/Users/hmziq/os/deploy/dokploy` (rebased onto latest `canary`; read-only — never modify), pinned at `d91e2029343738ac91a8416dbb60c9ce2494c391`, also fetchable as branch `reference` on `github.com:hmziqrs/dokploy` (full pin + replication command in `docs/master-plan.md`).

**Status: implemented and in hardening.** `core/` is a 14-crate Rust workspace (~2,175 tests passing, zero clippy warnings); `admin/` is a ~30-page Svelte 5 SPA. Do not create planning documents — the one plan is `docs/master-plan.md`. Every task comes from its backlog (§3–§7); when a task is big enough to need its own plan, create `docs/plans/<slug>.md` linked from the master plan row, and update the master plan row when done.

## The one plan

**`docs/master-plan.md`** — ground truth, settled rulings, tiered backlog (verification → backend → UI → tests → docs), open scope decisions, constraints. Read §2 (Rulings) to avoid re-litigating settled questions. `docs/archive/` holds all retired planning docs (audit, matrices, extracts, full conventions) — dead, for history only.

## Locked stack

| Layer | Choice |
|---|---|
| HTTP | Axum (tokio + tower + hyper) |
| ORM / DB | SeaORM / PostgreSQL 16+ |
| Queue | apalis, Postgres backend (no Redis) |
| Docker | bollard (local + SSH tunnel via russh) |
| Git | git2 (libgit2) |
| SSH / PTY | russh + russh-sftp / portable-pty |
| Proxy | Traefik or Caddy behind `ReverseProxy` trait; Rust writes dynamic config atomically |
| Auth | argon2id + opaque session tokens + RBAC; TOTP 2FA (`totp-rs`) |
| Email | lettre + minijinja templates |
| Git providers | octocrab (GitHub) + bespoke reqwest clients |
| Object storage | aws-sdk-s3 (S3/R2/MinIO) |
| Errors | thiserror per lib, anyhow only in `oxploy-cli`; RFC 9457 problem+json over HTTP |
| Logging / metrics / cron | tracing + tracing-subscriber / prometheus / tokio-cron-scheduler |
| IDs | ULID newtypes (never bare `String`) |
| Validation | garde (server) + zod (admin) |
| Admin SPA | Vite + Svelte 5 (runes), svelte-spa-router, shadcn-svelte, Tailwind v4, TanStack Query/Form/Table, bun |
| Tests | cargo test + rstest + insta + wiremock + testcontainers + proptest |

## Workspace (`core/crates/`)

`oxploy-cli` (binary entry, clap) · `oxploy-api` (Axum routers, WS, utoipa) · `oxploy-domain` (pure types & logic, no I/O) · `oxploy-infra` (SeaORM, bollard, git2, ssh, s3, fs) · `oxploy-jobs` (apalis workers: deploy, build, backup, restore, cleanup, scheduler) · `oxploy-auth` (argon2, sessions, RBAC, TOTP, API keys) · `oxploy-providers` (GitHub/GitLab/Gitea/Bitbucket) · `oxploy-traefik` + `oxploy-caddy` behind `oxploy-proxy` (`ReverseProxy` trait) · `oxploy-monitoring` (stats, alerts, access logs) · `oxploy-notifications` (12 channels) · `oxploy-templates` · `oxploy-test-support` (dev-dep only).

## Commands (all work)

```bash
just dev          # website + core + admin
just dev-core     # cargo run -p oxploy-cli -- serve
just dev-admin    # bun -C admin run dev   (Vite :5173, proxies /api and /ws)
just setup        # provision Swarm + network + dirs (--proxy traefik|caddy)
just setup-admin  # create initial admin user
just test         # core (cargo test --workspace) + admin (vitest)
just check        # clippy -D warnings + fmt --check + admin svelte-check
just fmt / just mup / just mdown   # format / migrate up / down
```

## Hard rules (15 — enforced in review and CI)

1. `#![deny(unsafe_code)]` per crate.
2. `thiserror` in libs; `anyhow` only in `oxploy-cli`.
3. Handlers return `Result<T, AppError>` → RFC 9457 problem+json; internal errors never leak.
4. No `unwrap()`/`expect()` outside tests and startup.
5. Enum dispatch over `Box<dyn>` for closed sets.
6. `&str` args, `Cow` for maybe-owns, `bytes::Bytes` for hot buffers.
7. Document cancellation safety on every `select!` arm.
8. `#[instrument]` on every public async fn; structured fields, never interpolation.
9. SeaORM: explicit `db.begin()` for multi-write; explicit `Set`/`NotSet`.
10. Migrations are append-only; fix forward.
11. CI gates: fmt, clippy `-D warnings`, nextest/test, cargo-deny, cargo-audit.
12. Body size limits on every route.
13. Rate-limit auth endpoints (`tower_governor`).
14. No async trait objects in hot paths.
15. ULID newtypes for every identifier.

## Security patterns

argon2id (m=19456 KiB, t=2, p=1) · session cookie `__Host-oxploy_session` (Secure, HttpOnly, SameSite=Lax; SHA-256 stored; 3-day expiry, 24 h rolling refresh) · TOTP + argon2-hashed recovery codes · `DokployPath` rejects traversal · no shell concatenation, only `Command::arg` · AES-256-GCM at rest via `OXPLOY_DATA_KEY` · rustls only, never OpenSSL · paths rooted at `/etc/oxploy` (never `/etc/dokploy`).

## Architecture invariants

- **Build dispatch:** `oxploy-domain::build_type::BuildType` closed enum → `oxploy-jobs` matches statically; Railpack/Heroku/Paketo are error stubs (master plan B1).
- **Wire format:** enums serialize as their lowercase DB strings (`"nixpacks"`, `"idle"`, `"heroku_buildpacks"`) — plain strings, never PascalCase, never quoted/double-encoded; JSON body field names are snake_case (`private_key`, never `privateKey`).
- **Env resolution:** `Project.env → Environment.env → Service.env`, refs `${{project.VAR}}` / `${{environment.VAR}}` / `${{VAR}}`, cycle detection.
- **Deploy queue:** apalis + Postgres; one deployment per server via `pg_try_advisory_xact_lock(hashtext(server_id))`.
- **Zero-downtime:** Swarm `UpdateConfig { parallelism: 1, order: StartFirst, ... }`; rollback stores full app state.
- **Traefik configs:** atomic write (`NamedTempFile::persist`) to `/etc/oxploy/traefik/dynamic/{appName}.yml`.
- **Compose randomization:** 8-hex suffix on services/volumes/networks/configs/secrets; `dokploy-network` never suffixed.
- **WebSocket:** exactly six endpoints (`/ws/terminal`, `/ws/docker-container-logs/{id}`, `/ws/docker-container-terminal/{id}`, `/ws/listen-deployment/{id}`, `/ws/listen-docker-stats-monitoring/{id}`, `/ws/drawer-logs`); auth via session cookie or `Sec-WebSocket-Protocol: bearer.{api_key}`; ping every 45 s.
- Every Rust module's `lib.rs` opens with `//! Maps to: dokploy/...` citing the upstream file.

## UI parity (hard rule)

The admin SPA is visually 1:1 with Dokploy: same layouts, components, variants, spacing, iconography, states. Framework differs (Svelte 5 + TanStack, not Next.js); the surface does not. Copy Tailwind classes verbatim from `dokploy/apps/dokploy/`. No "improvements" — diverge only for user-hostile upstream bugs, logged in `docs/ui-divergence.md`. Every UI change ships `admin/__visual_parity__/{page}/` screenshots + a delta report from visual comparison before merge.

## Tests

Bar: every upstream `__test__/**/*.test.ts` ported case-for-case, plus the added categories (proptest round-trips, insta snapshots, wiremock recordings, testcontainers e2e, RBAC matrix — full list in `docs/archive/test-parity-matrix.md`). Coverage floor: ≥85% on `oxploy-domain`/`oxploy-auth`. A flake is a bug: quarantine with `#[ignore]` + tracking issue, never rerun. Run: `just test`.
