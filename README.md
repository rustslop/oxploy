# Oxploy

A Rust-based Docker deployment platform — a 1:1 rewrite of [Dokploy](https://dokploy.com) (alternative to Coolify / Heroku). Single Rust binary backend (Axum + SeaORM + apalis + bollard + git2 + russh), Svelte 5 SPA admin (shadcn-svelte + TanStack Query/Form/Table), Traefik or Caddy for the reverse proxy, PostgreSQL for state.

> **Status — implemented, in hardening.** `core/` is a 14-crate Rust workspace (~2,175 tests passing); `admin/` is a ~30-page Svelte 5 SPA. Remaining work and priorities live in **[`docs/master-plan.md`](docs/master-plan.md)** — the single plan.

## Structure

| Path | Purpose |
|---|---|
| `core/` | Rust workspace: API, jobs, scheduler, monitoring, CLI (14 crates) |
| `admin/` | Vite + Svelte 5 SPA — served as static assets by the core binary |
| `website/` | Public marketing site (Astro, TypeScript, Cloudflare) |
| `docs/` | `master-plan.md` (the plan) + `archive/` (retired planning docs) + `plans/` (sub-plans) |
| `dokploy/` | Empty placeholder — the upstream reference checkout lives at `/Users/hmziq/os/deploy/dokploy` (read-only), pinned at `d91e20293`; replicate via `git clone -b reference git@github.com:hmziqrs/dokploy.git` (full pin in `docs/master-plan.md`) |

## Quick start

```bash
just install        # bun install for admin + website
just setup          # provision Docker Swarm + network + data dirs (--proxy traefik|caddy)
just setup-admin    # create the initial admin user
just dev            # website + core + admin dev servers together

just test           # core (cargo test --workspace) + admin (vitest)
just check          # clippy -D warnings + fmt --check + admin svelte-check
```

## Prerequisites

- [Rust](https://rustup.rs/) (pinned via `core/rust-toolchain.toml`, currently 1.88)
- [Bun](https://bun.sh/) (admin SPA + website)
- Docker with Swarm enabled (`docker swarm init`)
- PostgreSQL 16+ (or `just dev-docker` for a compose-managed one)
- Traefik 3+ (auto-installed by `oxploy setup` on a target server)

## Contributing

Read **`CLAUDE.md`** (conventions, hard rules, architecture invariants) and **`docs/master-plan.md`** (what to work on, in what order). UI changes must pass the visual-parity gate; parity with Dokploy is measured end-to-end per capability, not by file names.
