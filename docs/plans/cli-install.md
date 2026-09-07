# Sub-plan: CLI, install, image & config surface

> Coverage-audit round 2 (2026-09-07), CLI/install/config auditor. Master plan: `docs/master-plan.md` §11.
> Upstream ref: `apps/dokploy/{setup.ts,reset-password.ts,scripts/}`, `apps/dokploy/docker/`, `packages/server/src/setup/*`, upstream install.sh.

## Goal

Operators can install, boot, upgrade, recover, and configure Oxploy with the same guarantees upstream gives — no silent non-execution, no dead config.

## Current state (verified)

Boot order is sound (arguably better than upstream: stale-deployment cancel runs first; graceful shutdown and `doctor` are oxploy-ahead). Scheduled shell schedules work. **But scheduled DB/volume backups never fire (owned by databases-backups #3 — root cause shared), the shipped image can't run Nixpacks builds, secret rotation bricks 2FA with no recovery tool, and there is no update mechanism.**

## Tasks

| # | Pri | Task | Upstream ref | Acceptance |
|---|-----|------|--------------|------------|
| 1 | P0 | Bake build tooling into the image: nixpacks CLI, docker CLI, git-lfs (railpack/pack when B1 lands) | upstream Dockerfile apt installs | Nixpacks build succeeds in the published image |
| 2 | P0 | Secret-rotation migration: `oxploy migrate-secret --old --new` re-encrypts AES-GCM data + 2FA secrets (equivalent of `migrate-auth-secret.ts`) | `scripts/migrate-auth-secret.ts` | Rotating `OXPLOY_DATA_KEY`/`OXPLOY_SECRET` keeps 2FA + stored creds working |
| 3 | P1 | `serve` boot self-heals: create data dirs + default traefik config (not just warn); write default `middlewares.yml` | `server.ts` prod block, `createDefaultMiddlewares` | Bare `oxploy serve` on empty host reaches ready state |
| 4 | P1 | Update mechanism: `RELEASE_TAG`/version pinning, `install.sh update` mode, version surfaced on health endpoint + boot log | docs/manual-installation, `install.sh -s update` | Operator upgrades with one command; version visible |
| 5 | P1 | Traefik port/version env overrides (`TRAEFIK_PORT`, `_SSL_PORT`, `_HTTP3_PORT`, `_VERSION`) | `traefik-setup.ts:17-23` | Host with occupied 80/443 can deploy oxploy |
| 6 | P1 | Dockerfile HEALTHCHECK (`/api/v1/health`) + init process (tini or equivalent) for zombie reaping | upstream Dockerfile | `docker ps` shows health; no zombies |
| 7 | P2 | Installer hardening: port 80/443/3000 pre-checks, advertise-addr detection (not hardcoded 127.0.0.1), health-wait in standalone mode | upstream install.sh | Install works on multi-interface hosts |
| 8 | P2 | Config truthfulness: remove/fix dead `OXPLOY_HOST`; `oxploy config` prints live config from env/flags; document full env surface (`TZ`, `POSTGRES_WAIT_TIMEOUT/_RETRY`, `DOCKER_HOST`, oxploy-only vars) | `.env` scan | `oxploy config` output matches actual behavior |
| 9 | P2 | `reset-password` falls back to instance owner when `--email` omitted | `reset-password.ts` | Lockout recovery without knowing the email |
| 10 | P2 | Boot restart notifications: emit `ServerRestart` event (dispatch exists; fires never) | `utils/notifications/dokploy-restart.ts` | Channel subscribed to restart gets notified on boot |

Scheduled DB/volume backup crons are tracked in databases-backups #3 (same scheduler work); webhook restriction flag `remote_servers_only` in schema-parity batch C.

## Verification gate

Image build + container e2e: fresh boot self-heals, HEALTHCHECK green, nixpacks build inside container, secret rotation roundtrip, `oxploy config` truthfulness test.
