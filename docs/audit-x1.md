# Audit X1 — Dokploy Feature Inventory vs Oxploy Implementation Status

> Line-by-line code review of all routers, admin SPA pages, backend infra crates, and Dokploy comparison files. Identifies what's done, what's partial, what's missing, and what's broken.

---

## Summary Scorecard

**Audit lens: parity vs. `dokploy/` — what's missing, broken, or wrong, not file/LOC vanity.**

| Area | Dokploy | Oxploy Status | Detail |
|------|--------|---------------|--------|
| API Routers | 48 | **Partial** (42 routers + 3 extras = 45 files, 163 routes) | Missing 6 dokploy routers (see §1); 3 extras (auth, health, monitoring) |
| DB Schema | 41 | **Done** (63 entities, 11 migrations) | More entities than Dokploy (notification channels split, org/RBAC tables) |
| Services / CRUD | 42 | **Done** (205 functions across 3 service files) | `auth.rs`(21), `core.rs`(42), `infra.rs`(142) |
| Docker Client | 1 | **Done** (694 lines, 37 methods) | bollard wrapper: containers, images, services, exec, networks |
| Git Client | 1 | **Done** (395 lines, 21 functions) | git2: clone, branch, push, pull, SSH/HTTPS auth |
| SSH Client | 1 | **Done** (341 lines, 14 functions) | russh: exec, PTY, SFTP |
| S3 Client | 1 | **Done** (~296 lines, 9 functions) | aws-sdk-s3: put/get/delete/list/copy |
| Build Pipeline | 10 | **Partial** (3/6 builders working) | Dockerfile, Nixpacks, Static done; Railpack, Heroku, Paketo stubs |
| Deploy Pipeline | 4 | **Done** (1,126 lines) | Full app+compose deploy with Swarm, advisory locks, Traefik |
| Git Providers | 7 | **Done** (4 clients + webhooks + tests) | GitHub, GitLab, Gitea, Bitbucket |
| Traefik | 8 | **Done** (1,590 lines) | Writer, reader, labels, setup |
| WebSocket | 6 | **Done** (773 lines, 6 endpoints) | terminal, logs, exec, stats, deployment, drawer |
| Database Adapters | 7 | **Done** (all 6 DBs + deploy, 60 endpoints) | Postgres, MySQL, MariaDB, Mongo, Redis, LibSQL — Docker container provisioning |
| Notification Channels | 8 | **Done** (7 channels + dispatcher) | Slack, Telegram, Discord, Email, Gotify, Ntfy, Webhook |
| Compose Subsystem | 9 | **Done** (9 modules) | Parse, validate, randomize, serialize |
| Monitoring | 1 (Go) | **Done** (4 modules) | Health, metrics, watcher, storage |
| Auth System | better-auth | **Done** (16 modules) | Password, session, RBAC, 2FA, API keys, banning, lockout, impersonation |
| Templates | 1 | **Done** (6 modules + 30 tests) | Helpers, compose, dockerfile, nginx, traefik, processors |
| Admin Pages | 37 | **Partial** (30 pages) | Missing settings pages: audit-logs, billing, invoices, license, per-server config, sso, whitelabeling. Missing dashboard pages: requests, traefik. |
| Notification events | 8 | **Partial** (5/8) | Missing: `build-success`, `dokploy-backup`, `dokploy-restart` |
| Restore subsystem | 7 engines | **Missing** (0) | Backup → S3 works; **no restore from S3** for any engine (postgres/mysql/mariadb/mongo/libsql/compose/web-server) |
| Cron driver | enterprise.ts | **Stub** | `tokio-cron-scheduler` listed in stack but never instantiated — schedule.rs exists but nothing fires |
| Startup recovery | cancel-deployments.ts | **Missing** | Restart leaves Running deploys locked forever via advisory lock |
| Remote Docker (SSH tunnel) | servers/remote-docker.ts | **Missing** | Oxploy can only deploy to its own host |
| Tests | 48 vitest | **Partial** (15 Rust integration files + 8 E2E + ~39 inline unit test modules) | Providers, auth, notifications good; compose/env/docker missing |
| **Deep Audit** | — | **17 critical issues found** | Fake pagination, zero RBAC, in-memory sessions, encryption unwired, permissive CORS, **~250+ missing endpoints**, 3 unconnected WS, mock AccessLogs, `/etc/dokploy` path split, `unreachable!()` panic, **patches stored but never applied**, **no remote-shell exec (44 dokploy call sites)**, **0 email templates**, **3/14 crates have `deny(unsafe_code)`**, **no body limits on any route**, **5.7% tracing coverage**, **590 unwrap/expect outside tests** |

> **Architecture note (added):** Dokploy is a **4-app architecture**: `apps/dokploy` (Next.js + tRPC), `apps/api` (Hono + Inngest deployment runner), `apps/schedules` (Hono + BullMQ + 3 cron workers + Redis), `apps/monitoring` (Go + alert thresholds). Oxploy collapses `api` + `schedules` into the single `oxploy-jobs` crate (apalis + Postgres) — but the cron + worker logic is a stub, and there is no equivalent of the dokploy job-runner concurrency-by-server architecture.

---

## 1. API Routers (48 Dokploy → 42 implemented + 3 extras)

**Status: 42 of 48 dokploy router *files* implemented. But router-file existence is misleading: ~80% of dokploy procedures inside those routers are missing. See Tier 4 in the Plan for real endpoint gap (~250+ procedures, not 78 as previously claimed).**

| # | Dokploy Router | Oxploy Router | Endpoints | Status |
|---|---------------|---------------|-----------|--------|
| 1 | `admin.ts` | `admin.rs` | POST /admin/setup | **Full** |
| 2 | `ai.ts` | `ai.rs` | 5 CRUD endpoints | **Full** |
| 3 | `application.ts` | `application.rs` | 11 endpoints (CRUD + deploy/stop/start/redeploy/reload/save-env) | **Full** |
| 4 | `audit-log.ts` | *(no router)* | — | **Missing** — entity exists, nothing writes to it, no read API |
| 5 | `backup.ts` | `backup.rs` | 4 CRUD endpoints | **Full** |
| 6 | `bitbucket.ts` | *(no router; client exists in providers crate)* | — | **Missing** |
| 7 | `certificate.ts` | `certificate.rs` | 3 endpoints (list/get/delete) | **Full** |
| 8 | `cluster.ts` | `cluster.rs` | 3 endpoints (status/join/leave) — real Swarm inspect | **Full** |
| 9 | `compose.ts` | `compose.rs` | 7 endpoints (CRUD + deploy/stop/start) | **Full** |
| 10 | `custom-role.ts` | *(no router)* | — | **Missing** — beyond built-in Owner/Admin/Member |
| 11 | `deployment.ts` | `deployment.rs` | 2 endpoints (list/get) | **Full** |
| 12 | `destination.ts` | `destination.rs` | 5 endpoints (CRUD + test — real S3 list_objects) | **Full** |
| 13 | `docker.ts` | `docker.rs` | 8+ endpoints — real bollard Docker API calls | **Full** |
| 14 | `domain.ts` | `domain.rs` | 4 endpoints | **Full** |
| 15 | `environment.ts` | `environment.rs` | 2 endpoints | **Full** |
| 16 | `git-provider.ts` | `git_provider.rs` | 4 endpoints | **Full** |
| 17 | `gitea.ts` | *(no router; client exists in providers crate)* | — | **Missing** |
| 18 | `github.ts` | `github.rs` | 3 endpoints (installations/webhook/refresh) | **Full** |
| 19 | `gitlab.ts` | *(no router; client exists in providers crate)* | — | **Missing** |
| 20 | `libsql.ts` | `libsql.rs` | 10 endpoints (CRUD + deploy/stop/start/save-env/save-conn/stats) | **Full** |
| 21 | `license-key.ts` | *(no router)* | — | **Missing** (cloud/enterprise) |
| 22 | `mariadb.ts` | `mariadb.rs` | 10 endpoints | **Full** |
| 23 | `mongo.ts` | `mongo.rs` | 10 endpoints | **Full** |
| 24 | `mount.ts` | `mount.rs` | 4 endpoints | **Full** |
| 25 | `mysql.ts` | `mysql.rs` | 10 endpoints | **Full** |
| 26 | `notification.ts` | `notification.rs` | 6 endpoints (CRUD + test — real message dispatch) | **Full** |
| 27 | `organization.ts` | `organization.rs` | 4 endpoints | **Full** |
| 28 | `patch.ts` | `patch.rs` | 5 endpoints | **Full** |
| 29 | `port.ts` | `port.rs` | 4 endpoints | **Full** |
| 30 | `postgres.ts` | `postgres.rs` | 10 endpoints | **Full** |
| 31 | `preview-deployment.ts` | `preview_deployment.rs` | 4 endpoints | **Full** |
| 32 | `project.ts` | `project.rs` | 5 endpoints — auto-creates default org | **Full** |
| 33 | `redirects.ts` | `redirects.rs` | 4 endpoints | **Full** |
| 34 | `redis.ts` | `redis.rs` | 10 endpoints | **Full** |
| 35 | `registry.ts` | `registry.rs` | 4 endpoints | **Full** |
| 36 | `rollbacks.ts` | `rollbacks.rs` | 5 endpoints (CRUD + restore) | **Full** |
| 37 | `schedule.ts` | `schedule.rs` | 5 endpoints | **Full** (but cron driver missing — see §13) |
| 38 | `security.ts` | `security.rs` | 4 endpoints | **Full** |
| 39 | `server.ts` | `server.rs` | 6 endpoints (CRUD + test — real TCP/SSH test) | **Full** |
| 40 | `settings.ts` | `settings.rs` | 2 endpoints (get/patch — admin-only) | **Full** |
| 41 | `ssh-key.ts` | `ssh_key.rs` | 4 endpoints | **Full** |
| 42 | `sso.ts` | *(no router; entity exists)* | — | **Missing** (cloud/enterprise) |
| 43 | `stripe.ts` | *(cloud-only)* | — | **Intentionally skipped** |
| 44 | `swarm.ts` | `swarm.rs` | 3 endpoints | **Full** |
| 45 | `tag.ts` | `tag.rs` | 5 endpoints (CRUD + assign/unassign) | **Full** |
| 46 | `user.ts` | `user.rs` | 8 endpoints (me/profile/change-pw/CRUD) | **Full** |
| 47 | `volume-backups.ts` | `volume_backups.rs` | 4 endpoints | **Full** |
| 48 | `whitelabeling.ts` | *(no router)* | — | **Missing** (cloud/enterprise) |

**Oxploy extras** (not in Dokploy routers list):
- `auth.rs` — explicit login/logout/register/2FA/password-reset (Dokploy uses `better-auth` embedded routes)
- `health.rs` — health check endpoint
- `monitoring.rs` — monitoring API

**Missing Oxploy routers for Dokploy equivalents:**

| Router | Cloud-gated? | Notes |
|--------|--------------|-------|
| `bitbucket` | no | provider client exists in `oxploy-providers`, just no router layer |
| `gitea` | no | same |
| `gitlab` | no | same |
| `audit_log` | no | entity exists; needs middleware that writes audit rows + read endpoints |
| `custom_role` | no | beyond built-in Owner/Admin/Member |
| `sso` | yes (enterprise) | OIDC/SAML provider config |
| `license_key` | yes (enterprise) | license validation |
| `whitelabeling` | yes (enterprise) | brand/theme overrides |
| `stripe` | yes (cloud-only) | billing |

---

## 2. Database Schema / Entities

### Dokploy DB Schema (41 files → 62 Oxploy entity modules)

**Status: COMPLETE — Oxploy has MORE entities than Dokploy (split notification types, org members, API keys, 2FA, invitations, etc.) — 62 entity modules total**

| # | Dokploy Schema | Oxploy Entity | Status |
|---|---------------|---------------|--------|
| 1 | `account.ts` | `account.rs` | Done |
| 2 | `ai.ts` | `ai.rs` | Done |
| 3 | `application.ts` | `application.rs` | Done |
| 4 | `audit-log.ts` | `audit_log.rs` | Done |
| 5 | `backups.ts` | `backup.rs` | Done |
| 6 | `bitbucket.ts` | `bitbucket.rs` | Done |
| 7 | `certificate.ts` | `certificate.rs` | Done |
| 8 | `compose.ts` | `compose.rs` | Done |
| 9 | `deployment.ts` | `deployment.rs` | Done |
| 10 | `destination.ts` | `destination.rs` | Done |
| 11 | `domain.ts` | `domain.rs` | Done |
| 12 | `environment.ts` | `environment.rs` | Done |
| 13 | `git-provider.ts` | `git_provider.rs` | Done |
| 14 | `gitea.ts` | `gitea.rs` | Done |
| 15 | `github.ts` | `github.rs` | Done |
| 16 | `gitlab.ts` | `gitlab.rs` | Done |
| 17 | `libsql.ts` | `libsql.rs` | Done |
| 18 | `mariadb.ts` | `mariadb.rs` | Done |
| 19 | `mongo.ts` | `mongo.rs` | Done |
| 20 | `mount.ts` | `mount.rs` | Done |
| 21 | `mysql.ts` | `mysql.rs` | Done |
| 22 | `notification.ts` | `notification.rs` + split channel entities | Done (enhanced) |
| 23 | `patch.ts` | `patch.rs` | Done |
| 24 | `port.ts` | `port.rs` | Done |
| 25 | `postgres.ts` | `postgres.rs` | Done |
| 26 | `preview-deployments.ts` | `preview_deployment.rs` | Done |
| 27 | `project.ts` | `project.rs` | Done |
| 28 | `redirects.ts` | `redirect.rs` | Done |
| 29 | `redis.ts` | `redis.rs` | Done |
| 30 | `registry.ts` | `registry.rs` | Done |
| 31 | `rollbacks.ts` | `rollback.rs` | Done |
| 32 | `schedule.ts` | `schedule.rs` | Done |
| 33 | `security.ts` | `security.rs` | Done |
| 34 | `server.ts` | `server.rs` | Done |
| 35 | `session.ts` | `session.rs` | Done |
| 36 | `ssh-key.ts` | `ssh_key.rs` | Done |
| 37 | `sso.ts` | `sso_provider.rs` | Done |
| 38 | `tag.ts` | `tag.rs` + `project_tag.rs` | Done (enhanced) |
| 39 | `user.ts` | `user.rs` | Done |
| 40 | `volume-backups.ts` | `volume_backup.rs` | Done |
| 41 | `web-server-settings.ts` | `web_server_settings.rs` | Done |

**Oxploy entities with no Dokploy equivalent (ADDED):**
- `api_key.rs` — API key management with rate limiting
- `custom_notification.rs` — Custom webhook notifications
- `discord.rs` — Discord channel config (split from notification)
- `email_notification.rs` — Email channel config
- `enums.rs` — Shared enum types
- `gotify.rs` — Gotify channel config
- `invitation.rs` — Organization invitations
- `lark.rs` — Lark/Feishu channel
- `mattermost.rs` — Mattermost channel
- `member.rs` — Organization members
- `ntfy.rs` — ntfy channel config
- `organization.rs` — Organizations
- `organization_role.rs` — Org role definitions
- `pushover.rs` — Pushover channel
- `resend.rs` — Resend email channel
- `slack.rs` — Slack channel config
- `teams.rs` — Microsoft Teams channel
- `telegram.rs` — Telegram channel config
- `two_factor.rs` — 2FA secrets
- `verification.rs` — Email verification tokens

---

## 3. Services / Business Logic

### Dokploy Services (42 files) → Oxploy DB Services + Routers

**Status: DONE — 205 CRUD service functions across 3 service files. Every entity has create/find/list/update/delete.**

| Service File | Lines | Functions | Coverage |
|-------------|-------|-----------|----------|
| `services/auth.rs` | 977 | 21 | user, account, session, api_key, two_factor CRUD |
| `services/core.rs` | 1,393 | 42 | organization, project, environment, application, compose, deployment, server, schedule CRUD |
| `services/infra.rs` | 2,098 | 142 pub (144 total) | registry, ssh_key, destination, backup, certificate, domain, git_provider, notification, tag, ai, postgres, mysql, mariadb, mongo, redis, libsql, mount, port, security, redirect, patch, rollback, preview_deployment, volume_backup, web_server_settings |

Business logic that Dokploy puts in service files lives in Oxploy's routers + job crates.

---

## 4. Builders / Build Types

### Dokploy (10 files) → Oxploy

**Status: PARTIAL — Build dispatch exists in jobs crate, individual builders not fully implemented.**

| # | Dokploy Builder | Oxploy Target | Status |
|---|----------------|---------------|--------|
| 1 | `nixpacks.ts` | `build_type::BuildType::Nixpacks` | Dispatch arm exists |
| 2 | `railpack.ts` | `build_type::BuildType::Railpack` | Dispatch arm exists |
| 3 | `docker-file.ts` | `build_type::BuildType::Dockerfile` | Dispatch arm exists |
| 4 | `heroku.ts` | `build_type::BuildType::Buildpacks(Heroku)` | Dispatch arm exists |
| 5 | `paketo.ts` | `build_type::BuildType::Buildpacks(Paketo)` | Dispatch arm exists |
| 6 | `static.ts` | `build_type::BuildType::Static` | Dispatch arm exists |
| 7 | `compose.ts` | Compose deploy path | Partial |
| 8 | `drop.ts` | Zip-upload path | **Missing** |
| 9 | `utils.ts` | `build::util` | Partial |
| 10 | `index.ts` | `build::dispatch` | Done (enum dispatch) |

`oxploy-domain::build_type.rs` defines all variants. `oxploy-jobs::build.rs` contains build orchestration logic.

---

## 5. Git Providers

### Dokploy (7 files) → Oxploy Providers Crate

**Status: DONE — All providers and webhooks implemented with tests.**

| # | Dokploy Provider | Oxploy Module | Lines | Tests | Status |
|---|-----------------|---------------|-------|-------|--------|
| 1 | `github.ts` | `providers::github` | 367 | `client_github.rs`, `webhook_github.rs` | Done |
| 2 | `gitlab.ts` | `providers::gitlab` | 459 | `client_gitlab.rs`, `webhook_gitlab.rs` | Done |
| 3 | `gitea.ts` | `providers::gitea` | 372 | `client_gitea.rs`, `webhook_gitea.rs` | Done |
| 4 | `bitbucket.ts` | `providers::bitbucket` | 416 | `client_bitbucket.rs`, `webhook_bitbucket.rs` | Done |
| 5 | `git.ts` | `oxploy-infra::git` | 395 | — | Done |
| 6 | `raw.ts` | Raw compose provider | — | — | Partial |
| 7 | `docker.ts` | `providers::registry` | — | `webhook_registry.rs` | Done |

**Shared modules:**
- `providers::webhook` (~200 lines) — `GitProvider` detection, `WebhookEvent` parsing (Push, PullRequest, Tag, Deployment)
- `providers::error` — Provider error types

---

## 6. Traefik Integration

### Dokploy (8 files) → Oxploy Traefik Crate + Domain Traefik Types

**Status: DONE — Config writer, reader, labels, setup all implemented. Domain types for dynamic config exist.**

| # | Dokploy Module | Oxploy Module | Lines | Status |
|---|---------------|---------------|-------|--------|
| 1 | `application.ts` | `oxploy-domain::traefik` | 529 | Done (TraefikDynamicConfig, Router, Service, Middleware, TLS) |
| 2 | `domain.ts` | Domain routing rules in domain types | — | Done |
| 3 | `file-types.ts` | `oxploy-traefik::labels` | 267 | Done (Docker label generation) |
| 4 | `middleware.ts` | Middleware types in `oxploy-domain::traefik` | — | Done (TraefikMiddleware) |
| 5 | `redirect.ts` | Redirect middleware types | — | Partial |
| 6 | `security.ts` | Security middleware types | — | Partial |
| 7 | `types.ts` | `oxploy-domain::traefik` | — | Done |
| 8 | `web-server.ts` | `oxploy-traefik::setup` | 475 | Done |

**Oxploy traefik crate (1,590 lines):**
- `writer.rs` (623 lines) — Atomic YAML config writer with tempfile::NamedTempFile::persist
- `setup.rs` (475 lines) — Traefik directory init, default configs (acme.json, traefik.yml)
- `labels.rs` (267 lines) — Docker/Compose label generation from domain types
- `reader.rs` (135 lines) — Config file reader and directory listing

---

## 7. WebSocket Endpoints

### Dokploy (6 endpoints) → Oxploy

**Status: DONE — All 6 WebSocket endpoints implemented in `ws.rs` (773 lines).**

| # | Dokploy WS | Endpoint | Oxploy | Status |
|---|-----------|----------|--------|--------|
| 1 | `terminal.ts` | `/ws/terminal` | SSH terminal via russh PTY (bidirectional) | Done |
| 2 | `docker-container-logs.ts` | `/ws/docker-container-logs/{id}` | Container log streaming via bollard | Done |
| 3 | `docker-container-terminal.ts` | `/ws/docker-container-terminal/{id}` | Interactive container exec via bollard | Done |
| 4 | `listen-deployment.ts` | `/ws/listen-deployment/{id}` | Deployment log file streaming | Done |
| 5 | `docker-stats.ts` | `/ws/listen-docker-stats-monitoring/{id}` | Container stats streaming | Done |
| 6 | `drawer-logs.ts` | `/ws/drawer-logs` | Arbitrary log file streaming | Done |

---

## 8. Compose Subsystem

### Dokploy (9 modules) → Oxploy Domain

**Status: COMPLETE — All compose modules implemented.**

| # | Dokploy Module | Oxploy Module | Status |
|---|---------------|---------------|--------|
| 1 | `index.ts` | `compose::mod.rs` | Done |
| 2 | `root.ts` | `compose::root.rs` | Done |
| 3 | `service.ts` | `compose::service.rs` | Done |
| 4 | `volume.ts` | `compose::volume.rs` | Done |
| 5 | `network.ts` | `compose::network.rs` | Done |
| 6 | `root-network.ts` | `compose::root_network.rs` | Done |
| 7 | `secrets.ts` | `compose::secrets.rs` | Done |
| 8 | `configs.ts` | `compose::configs.rs` | Done |
| 9 | randomization | `compose::randomize.rs` | Done |
| 10 | — | `compose::validation.rs` | Done (added) |

---

## 9. Notification System

### Channels (transports)

**Status: 7/8 dokploy channels implemented as transports; 4 oxploy entities exist with no channel impl.**

| # | Channel | Oxploy | Status |
|---|---------|--------|--------|
| 1 | Discord | `channels::discord` | Done |
| 2 | Slack | `channels::slack` | Done |
| 3 | Telegram | `channels::telegram` | Done |
| 4 | Email | `channels::email` | Done |
| 5 | Gotify | `channels::gotify` | Done |
| 6 | ntfy | `channels::ntfy` | Done |
| 7 | Custom Webhook | `channels::webhook` | Done |
| 8 | Lark | DB entity only | **Missing channel impl** |
| 9 | Mattermost | DB entity only | **Missing channel impl** |
| 10 | Microsoft Teams | DB entity only | **Missing channel impl** |
| 11 | Pushover | DB entity only | **Missing channel impl** |
| 12 | Resend | DB entity only | **Missing channel impl** |

### Event types (what triggers a notification)

**Status: 5/8 dokploy event types — `build-success`, `dokploy-backup`, `dokploy-restart` are not implemented.**

| Dokploy event | `NotificationEvent` variant | Status |
|---------------|-----------------------------|--------|
| `build-error` | `AppBuildError` | Done |
| `database-backup` | `DatabaseBackup` | Done |
| `volume-backup` | `VolumeBackup` | Done |
| `docker-cleanup` | `DockerCleanup` | Done |
| `server-threshold` | `ServerThreshold` | Done |
| `build-success` | — | **Missing** |
| `dokploy-backup` (control-plane self-backup) | — | **Missing** |
| `dokploy-restart` | — | **Missing** |

---

## 10. Database Adapters

### Dokploy (7 files) → Oxploy

**Status: FULL — All 6 database types have complete Docker-based provisioning with deploy/stop/start/stats.**

| # | Database | Oxploy Router | Endpoints | Status |
|---|----------|---------------|-----------|--------|
| 1 | PostgreSQL | `postgres.rs` | 10 (CRUD + deploy/stop/start/save-env/save-conn/change-status/stats) | **Full** — Docker image pull, container create+start, env var injection |
| 2 | MySQL | `mysql.rs` | 10 | **Full** — Same Docker-backed pattern |
| 3 | MariaDB | `mariadb.rs` | 10 | **Full** — Same Docker-backed pattern |
| 4 | MongoDB | `mongo.rs` | 10 | **Full** — Same Docker-backed pattern |
| 5 | Redis | `redis.rs` | 10 | **Full** — Same Docker-backed pattern |
| 6 | libsql | `libsql.rs` | 10 | **Full** — Same Docker-backed pattern |
| 7 | Deploy logic | `databases::deploy.rs` | — | **Full** — Database-specific env vars, container lifecycle |

**Infra databases directory:**
- `mod.rs`
- `deploy.rs` — Database deploy logic
- `types.rs` — Shared types

---

## 11. Auth System

### Dokploy (better-auth) → Oxploy Auth Crate (18 modules, ~3,573 lines)

**Status: well-implemented as a *library*; under-wired into routers, and no permission resolver.**

| Feature | Oxploy Module | Library Done? | Wired in routers? |
|---------|---------------|---------------|-------------------|
| Login/Register | `routers::auth` + `session` | Yes | Yes |
| Session storage | `session::InMemorySessionStore` | **No — in-memory only**; SeaORM-backed store missing | Yes (broken) |
| Cookie auth (`__Host-oxploy_session`) | `cookie` | Yes | Yes |
| Password hashing (argon2id) | `password` | Yes | Yes |
| RBAC types (Action × ResourceType × Permission) | `rbac` (546 lines) | Yes | **No — 204/213 handlers discard `_auth`** |
| RBAC permission resolver service | — | **No — equivalent of dokploy `services/permission.ts` missing** | n/a |
| Impersonation | `impersonation` | Yes | Yes |
| Account lockout | `lockout` | Yes | Yes |
| Password reset | `reset` | Yes (but returns URL in body — see Tier 2 #11) | Yes (broken) |
| 2FA TOTP | `totp` | Yes (secret/QR/verify) | **Yes** (enroll/verify/challenge/disable/backup-codes — 5 endpoints) |
| 2FA recovery codes | `recovery` | Yes | Yes |
| 2FA challenge flow | `challenge` (140 lines) | Yes | Yes |
| User banning | `banning` | Yes | Yes |
| API Keys | `api_key` (386 lines, generate/hash/verify/CRUD/rate-limiter) | Yes | **No router** |
| Email verification | `verification` (272 lines, tokens for email/reset/invitation) | Yes | **No `/auth/verify-email` endpoint** |
| OAuth/SSO | `oauth` (125 lines) | **Types only — no token exchange impl** | No |
| Encryption (AES-256-GCM) | `encryption` | Yes | **No production caller** (Tier 2 #8) |
| WS auth | `ws_auth` | Yes | Yes |
| Rate limiting | `tower_governor` | **Dependency listed, never imported** | No |

**Test coverage:** `tests/rbac_matrix.rs` exists.

> **Correction:** prior audit revisions marked TOTP/Verification as "Partial — entity exists." The library is fully implemented (TOTP 230 lines, Verification 272 lines) and TOTP is wired into 5 endpoints. Verification is not wired into a router endpoint. API Keys are fully built but not exposed. `cookie.rs` and `challenge.rs` were missed from the prior 16-module count (real total: 18).

---

## 12. Monitoring

### Dokploy (Go service) → Oxploy Monitoring Crate

**Status: DONE — 4 modules fully implemented.**

| Module | Oxploy | Lines | Status |
|--------|--------|-------|--------|
| Container stats watcher | `container_watcher.rs` | ~150 | Done — Docker event subscription, live state map |
| Health checks | `health.rs` | 159 | Done — Container + host health (memory <10%, disk <5%) |
| Metrics collection | `metrics.rs` | 367 | Done — Container CPU%, memory, network I/O; host stats |
| Storage (JSONL rolling) | `storage.rs` | ~200 | Done — 288 points (24h @ 5min), rolling retention |
| Alert thresholds | — | — | **Missing** — No threshold → notification dispatch |

---

## 13. Job Queue / Workers

### Dokploy (BullMQ + Redis) → Oxploy Jobs Crate (apalis + Postgres)

**Status: deploy/build/backup/cleanup work; cron + startup recovery + restore are missing — all parity blockers.**

| Job Type | Oxploy | Status |
|----------|--------|--------|
| Deploy (Application) | `deploy.rs` | **Done** — advisory lock → env resolve → git clone → build → Swarm create/update → Traefik config → status update |
| Deploy (Compose) | `deploy.rs` | **Done** — Parse YAML → randomize → deploy via docker stack/compose |
| Deploy (Preview) | `deploy.rs` | Partial — Structure exists, PR webhook → ephemeral env not wired |
| Build | `build.rs` | **Done** — 3/6 builders work (Dockerfile, Nixpacks, Static); Railpack/Heroku/Paketo return `UnsupportedBuildType` |
| Backup | `backup.rs` | **Done** — DB dump → S3 upload → rotate old backups |
| **Restore** | — | **Missing — parity blocker** — no S3-backup → restore for any of 6 DBs or compose volumes |
| Cleanup | `cleanup.rs` | **Done** — Remove stopped containers, prune images |
| **Scheduler** | `scheduler.rs` | **Stub — parity blocker** — `tokio-cron-scheduler` (in stack table) never instantiated; Schedules page exists but nothing fires |
| **Startup recovery** | — | **Missing — parity blocker** — dokploy `utils/startup/cancel-deployments.ts` resets in-flight deploys on boot. Without it, a single failed deploy + restart leaves the advisory lock held → server permanently locked |
| Advisory lock | `layer.rs` | **Done** — `pg_try_advisory_xact_lock` per server |

---

## 14. Docker Integration

### Dokploy (dockerode) → Oxploy (bollard)

**Status: local Docker complete; remote Docker (SSH-tunnel) missing — parity blocker for multi-server fleets.**

| Feature | Oxploy | Status |
|---------|--------|--------|
| Docker client (local) | `docker::client` | Done |
| Docker client (SSH/remote) | `docker::client` | **Missing** — only Unix socket + platform defaults |
| Container CRUD | `list/start/stop/restart/remove/inspect` | Done |
| Image operations | `list/build/pull` | Done |
| Service operations | `create/update/inspect/list/remove` | Done (Swarm services) |
| Service create/update/inspect/list/remove | Swarm services | Done |
| Network create | Done |
| Exec create + start | Done |
| Container logs streaming | Done |
| Stats streaming | Done (via monitoring crate) |

---

## 15. CLI Commands

### Dokploy Scripts → Oxploy CLI

**Status: 5 commands implemented (audit previously listed only 4 — `setup` was missed).**

| Command | Status |
|---------|--------|
| `oxploy serve` | **Done** — HTTP server with graceful shutdown, DB + Docker init |
| `oxploy migrate` | **Done** — Run database migrations |
| `oxploy setup-admin` | **Done** — Create initial admin user |
| `oxploy setup` | **Done** — Provisions Docker Swarm + overlay network + data dirs; supports `--proxy traefik|caddy` (oxploy-only feature). Maps to dokploy `setup/setup.ts` orchestrator. |
| `oxploy config` | **Done** — Show current configuration |
| `oxploy reset-password` | **Missing** |
| `oxploy reset-2fa` | **Missing** |
| `oxploy wait-for-db` | **Missing** |
| `oxploy openapi` | **Missing** |
| `oxploy doctor` | **Missing** |

---

## 16. Templates System

### Dokploy (TOML templates) → Oxploy Templates Crate

**Status: DONE — All template modules implemented.**

| Module | Oxploy | Status |
|--------|--------|--------|
| TOML parsing | `lib.rs` | Done |
| Docker Compose generation | `compose.rs` | Done |
| Dockerfile generation | `dockerfile.rs` | Done |
| Nginx config | `nginx.rs` | Done |
| Traefik config | `traefik_config.rs` | Done |
| Variable helpers | `helpers.rs` | Done |
| Template processors | `processors.rs` | Done |

---

## 17. Admin SPA Pages

### Dokploy Pages → Oxploy Admin (30 pages, 37 routes)

**Status: WELL-IMPLEMENTED — Most pages have real functionality, forms, CRUD, and data binding. ~190 API methods defined in admin client.**

| # | Dokploy Page Area | Oxploy Page | Key Features | Real API | CRUD | Real-time |
|---|-------------------|-------------|-------------|----------|------|-----------|
| 1 | Dashboard | `Dashboard.svelte` | 4 stat cards, recent deployments, 15s auto-refresh | Yes | No | Polling |
| 2 | Login | `auth/Login.svelte` | Email/password, 2FA challenge, backup codes | Yes | No | No |
| 3 | Register | `auth/Register.svelte` | Full registration with Zod validation | Yes | No | No |
| 4 | Forgot Password | `auth/ForgotPassword.svelte` | Email form | Yes | No | No |
| 5 | Reset Password | `auth/ResetPassword.svelte` | Token + new password | Yes | No | No |
| 6 | Projects list | `Projects.svelte` | CRUD, search, card grid, create/edit/delete dialogs | Yes | Full | No |
| 7 | Project environments | `project/Environment.svelte` | Service grid, search, sort, filter, bulk actions, 10+ queries | Yes | Full | No |
| 8 | Application detail | `project/ApplicationDetail.svelte` | **14 tabs**, deploy/stop/start, env, domains, mounts, ports | Yes | Full | WS terminal |
| 9 | Compose detail | `project/ComposeDetail.svelte` | **10 tabs**, YAML editor+templates, containers, backups | Yes | Full | WS terminal |
| 10 | Database detail | `project/DatabaseDetail.svelte` | 4 tabs: deploy/stop/start, env, connection, backups | Yes | Full | No |
| 11 | Docker | `Docker.svelte` | 4 tabs, container start/stop/restart, terminal dialog | Yes | Partial | WS terminal |
| 12 | Monitoring | `Monitoring.svelte` | Chart.js charts, host+container stats, configurable polling | Yes | No | Polling |
| 13 | Deployments | `Deployments.svelte` | Table with status filter | Yes | Read-only | No |
| 14 | Schedules | `Schedules.svelte` | CRUD with cron expression | Yes | Full | No |
| 15 | Access Logs | `AccessLogs.svelte` | Table with filters | **Mock** | No | Mock polling |
| 16 | Swarm | `Swarm.svelte` | Nodes + services display | Yes | Read-only | No |
| — | Settings: Servers | `settings/Servers.svelte` | CRUD, test connection, SSH key selector, edit dialog | Yes | Full | No |
| — | Settings: Certificates | `settings/Certificates.svelte` | List + delete | Yes | Delete | No |
| — | Settings: Git Providers | `settings/GitProviders.svelte` | CRUD with type selection | Yes | Full | No |
| — | Settings: Notifications | `settings/Notifications.svelte` | 7 types with type-specific fields, test button | Yes | Full+Test | No |
| — | Settings: Registry | `settings/Registry.svelte` | CRUD with type badges | Yes | Full | No |
| — | Settings: SSH Keys | `settings/SSHKeys.svelte` | List + create + delete | Yes | Full | No |
| — | Settings: Cluster | `settings/Cluster.svelte` | Node list display | Yes | Read-only | No |
| — | Settings: Destinations | `settings/Destinations.svelte` | S3 destination CRUD | Yes | Full | No |
| — | Settings: Profile | `settings/Profile.svelte` | Edit name/email, change password, disable 2FA | Yes | Update | No |
| — | Settings: Two Factor | `settings/TwoFactor.svelte` | QR code, verify, disable, backup codes, multi-step enrollment | Yes | Enroll/Disable | No |
| — | Settings: Users | `settings/Users.svelte` | List, invite/create, delete | Yes | Full | No |
| — | Settings: Web Server | `settings/WebServer.svelte` | Read-only Traefik config | Yes | Read-only | No |
| — | Settings: AI | `settings/AI.svelte` | CRUD for AI providers | Yes | Full | No |
| — | Settings: Tags | `settings/Tags.svelte` | CRUD with search | Yes | Full | No |

**Admin shared components (8 custom):**
- `DeploymentLogs.svelte` — WebSocket deployment log viewer with auto-scroll
- `SearchCommand.svelte` — Command palette (Ctrl+K) searching nav/projects/services
- `SourceProviderForm.svelte` — Multi-tab form: GitHub/GitLab/Bitbucket/Gitea/Git/Docker/Upload
- `Terminal.svelte` — xterm.js terminal with WebSocket, FitAddon, WebLinksAddon
- `SidebarNav.svelte` — Two groups (Home: 8 items, Settings: 12 items)
- `Logo.svelte` — SVG shield logo
- `OnboardingLayout.svelte` — Alternative layout for onboarding/setup flows

**Admin API client:** 30+ namespaces, ~190 methods defined. Custom `useQuery`/`useMutation` hooks with Svelte 5 runes.

**Missing Dokploy pages (no Oxploy equivalent):**

| Page | Path in dokploy | Cloud-gated? |
|------|------------------|--------------|
| Accept invitation | `pages/accept-invitation/` | no |
| Requests log (HTTP request browser) | `pages/dashboard/requests.tsx` | no |
| Traefik file browser | `pages/dashboard/traefik.tsx` | no |
| Preview deployment management | (within project pages) | no |
| One-click app template browser | (within project pages) | no |
| Per-server config | `pages/dashboard/settings/server.tsx` | no — currently only `Servers.svelte` (the list) exists |
| Audit logs | `pages/dashboard/settings/audit-logs.tsx` | no |
| SSO config | `pages/dashboard/settings/sso.tsx` | yes (enterprise) |
| License | `pages/dashboard/settings/license.tsx` | yes (enterprise) |
| Whitelabeling | `pages/dashboard/settings/whitelabeling.tsx` | yes (enterprise) |
| Billing | `pages/dashboard/settings/billing.tsx` | yes (cloud) |
| Invoices | `pages/dashboard/settings/invoices.tsx` | yes (cloud) |
| Swagger/OpenAPI viewer | (dokploy embeds) | no |

**E2E tests:** 8 test files across auth, dashboard, docker, monitoring, projects, settings, compose, database. 2 vitest unit test files in `admin/src/lib/api/__tests__/`.

---

## 18. S3 / Object Storage

| Feature | Oxploy | Status |
|---------|--------|--------|
| S3 client wrapper | `oxploy-infra::s3` (~296 lines) | **Done** |
| Multi-provider support (S3, R2, MinIO) | `s3.rs` | **Done** |
| CRUD operations | put/get/delete/head/list/copy | **Done** |
| File upload/download | `upload_file`/`download_file` | **Done** |
| Backup storage integration | `oxploy-jobs::backup` | **Done** |

---

## 19. Infrastructure Utilities

### Dokploy Utils → Oxploy

| Feature | Oxploy | Lines | Status |
|---------|--------|-------|--------|
| Git clone (git2) | `oxploy-infra::git::operations` | 395 (21 fn) | **Done** — clone, branch, push, pull, SSH/HTTPS |
| SSH client (russh) | `oxploy-infra::ssh::client` | 341 (14 fn) | **Done** — exec, PTY, SFTP |
| Environment resolver | `oxploy-domain::env` | 660 | **Done** |
| Path validation | `oxploy-domain::path` | — | **Done** |
| Build type dispatch | `oxploy-domain::build_type` | 378 | **Done** |
| Swarm spec types | `oxploy-domain::swarm` | 343 | **Done** |
| Permissions model | `oxploy-domain::permissions` | 660 | **Done** |
| ULID types | `oxploy-domain::id` | — | **Done** (35+ newtypes) |
| Validation (garde) | `oxploy-domain::validate` | — | **Done** |
| Traefik types | `oxploy-domain::traefik` | 529 | **Done** |
| Access logging | — | — | **Missing** — dokploy `utils/access-log/{handler,types,utils}.ts`; Oxploy admin page is mock |
| Watch paths | — | — | **Missing** — dokploy `utils/watch-paths/should-deploy.ts` triggers redeploy on path patterns |
| GPU setup | — | — | **Missing** — dokploy `utils/gpu-setup.ts`; no NVIDIA passthrough |
| Server provisioning | — | — | **Missing** — no SSH-driven Docker/Traefik install |
| Cluster file upload | — | — | **Missing** — dokploy `utils/cluster/upload.ts` distributes files cluster-wide |
| AI provider selector | — | — | **Missing** — dokploy `utils/ai/select-ai-provider.ts`; oxploy router exists but has no selector logic |
| Process abstraction | — | — | **Missing** — dokploy `utils/process/{execAsync,spawnAsync,ExecError}.ts` is the unified shell layer used by 30+ call sites; oxploy uses `tokio::process::Command` ad-hoc, blocking the path to `execAsyncRemote` for SSH-tunneled commands |
| HubSpot tracking | — | — | **Missing (cloud-only)** — dokploy `utils/tracking/hubspot.ts` |

---

## 20. Test Coverage

### Dokploy Tests (48 vitest files) → Oxploy

**Status: PARTIAL — Some provider tests exist, most test parity targets not yet written. ~39 source files contain inline `#[cfg(test)]` unit test modules.**

| Test Area | Oxploy | Status |
|-----------|--------|--------|
| Provider clients (GitHub, GitLab, Gitea, Bitbucket) | `oxploy-providers/tests/` | Done (8 test files) |
| Webhook parsing/signatures | `oxploy-providers/tests/` | Done |
| RBAC matrix | `oxploy-auth/tests/rbac_matrix.rs` | Done |
| Notification channels | `oxploy-notifications/tests/channels.rs` | Done |
| Auth infra | `oxploy-test-support/tests/infra_auth_tests.rs` | Done |
| Compose randomize | — | **Missing** |
| Compose validation | — | **Missing** |
| Environment resolver | — | **Missing** |
| Docker utilities | — | **Missing** |
| Build dispatch | — | **Missing** |
| Traefik config | — | **Missing** |
| Template processing | — | **Missing** |
| Admin SPA (vitest) | `admin/src/lib/api/__tests__/` | Partial (2 files) |
| Admin SPA (e2e) | `admin/e2e/` | Partial |

---

## Plan

Order: **parity blockers → security/correctness → feature gaps → admin SPA → cloud/enterprise**.

Inside each tier, items are independent — pick any. Across tiers, finish the higher tier first (a security fix is wasted on a platform that's missing restore; a UI polish is wasted before the data it surfaces exists).

### Tier 1 — Parity blockers (oxploy is unusable as a Dokploy replacement until these land)

1. **Restore subsystem** — implement `oxploy-jobs::restore` mirroring `dokploy/utils/restore/{compose,libsql,mariadb,mongo,mysql,postgres,web-server}.ts`. Without restore, the existing backup pipeline is dead weight.
2. **Cron driver** — instantiate `tokio-cron-scheduler` (already in stack), wire it to the `schedule` entity. The Schedules page already exists in the UI; nothing fires today.
3. **Startup deployment-cancellation** — add a boot-time pass that resets `Running` deploys to `Cancelled`. Required to break the advisory-lock-after-crash deadlock (see #14).
4. **Remote Docker over SSH tunnel** — `DockerClient` only supports local Unix socket / TCP. Until SSH-tunneled Docker exists, oxploy can only deploy to its own host.
5. **3 stub builders** — Railpack (`build.rs:265`), Heroku (`:282`), Paketo (`:301`) return `UnsupportedBuildType` at runtime. Either implement them or hide them in the UI.

### Tier 2 — Security & correctness (must fix before exposing to users)

6. **DB-backed sessions** — `InMemorySessionStore` (`oxploy-auth/src/session.rs`) loses all sessions on restart. `create_session()` writes to DB; `validate_session()` reads from memory. Implement `DbSessionStore` against the `session` entity.
7. **Enforce RBAC on handlers** — 204/213 handlers extract `_auth: AuthUser` (underscore = discarded). Add `auth.require_permission(Resource::X, Action::Y)?` per handler. `oxploy-auth::rbac` is fully defined and unused.
8. **Wire AES-256-GCM encryption** — `oxploy-auth/src/encryption.rs` exposes working `encrypt`/`decrypt`, used by zero production code. Read `OXPLOY_DATA_KEY` at startup; apply to all secret-bearing entity fields (DB passwords, API keys, SSH keys, registry tokens, OAuth tokens).
9. **Real pagination** — every list endpoint does `Entity::find().all() → skip().take()`. Switch to SeaORM `offset()/limit()/count()`.
10. **SSH host key verification** — `check_server_key` (`ssh/client.rs:22-28`) always returns `Ok(true)`. Implement known_hosts.
11. **Don't return password-reset URL in response** — current handler echoes the token (comment: "For now return it for testing"). Email only.
12. **Rate-limit auth endpoints** — `tower_governor` is a workspace dep but never imported. `ApiError::RateLimited` is dead code.
13. **Restrict CORS** — `CorsLayer::permissive()` (`api/lib.rs:25`). Replace with allowed-origins list.
14. **Deployment status stuck on "Running"** — `application.rs:346` uses `let _ =` on the status update in the spawned task's error branch. If that update fails, the deploy holds the advisory lock forever, blocking all future deploys to the server. Combine fix with #3.
15. **Path split `/etc/dokploy` vs `/etc/oxploy`** — 9 files mix the two roots (deploy.rs, writer.rs, ws.rs, github.rs, storage.rs, constants.rs, path.rs, traefik/lib.rs, cli/main.rs). Pick one constant; route everything through it.

### Tier 3 — Critical bugs (wrong behaviour, low effort)

16. **`updated_at` returns `created_at`** in 6 routers: application.rs:51, compose.rs:48, notification.rs:34, server.rs:47, schedule.rs:46, project.rs:32.
17. **Hardcoded `organization_id = "default"`** at notification.rs:114. Read from auth context.
18. **Notification update ignores all fields except name**.
19. **`docker.rs` opens new Docker connection per request** instead of using `AppState.docker`.
20. **Gitea hardcoded URL** at deploy.rs:505 (`gitea.example.com`).
21. **`unreachable!("just created a mapping")`** at traefik/setup.rs:272 — replace with a proper error path (violates rust-conventions rule #4).
22. **Compose stop discards Docker errors** (compose.rs:282-293) then unconditionally sets DB status to Idle.
23. **Argon2 `default()` instead of explicit OWASP params** (password.rs:29) — current crate defaults match m=19456,t=2,p=1 but a future version could silently change them.
24. **Admin: Deployments.svelte camelCase** — `startedAt`/`finishedAt` should be `started_at`/`finished_at`.
25. **Admin: Environment.svelte passes envId as project_id** to `composeApi.create`.
26. **Admin: ApplicationDetail.svelte initialises `envVars = {}`** and never fetches existing values.
27. **Admin: DashboardLayout.svelte hardcodes user** — should call `usersApi.me()`.
28. **Admin: Monitoring.svelte fake network chart** — uses `memory` and `disk * 0.3` instead of `network_in_mb`/`network_out_mb`.

### Tier 4 — Missing endpoints (verified: ~250+ procedures, not 78)

Per-router gap, measured against `dokploy/apps/dokploy/server/api/routers/{name}.ts`. The number after "→" is **oxploy implemented / dokploy total**.

29. **Application** (6 / 31, **25 missing**): per-provider save endpoints (saveGithubProvider, saveGitlabProvider, saveBitbucketProvider, saveGiteaProvider, saveDockerProvider, saveGitProvider, disconnectGitProvider), saveBuildType, deploy/redeploy/reload/cancelDeployment/cleanQueues/clearDeployments/killBuild, markRunning, dropDeployment, readTraefikConfig/updateTraefikConfig, refreshToken, readAppMonitoring, search, readLogs, move.
30. **Compose** (5 / 31, **26 missing**): per-provider git endpoints, **template subsystem entirely missing** (deployTemplate/templates/getTags/processTemplate/previewTemplate/import), deploy/redeploy/cancelDeployment/cleanQueues/clearDeployments/killBuild, getConvertedCompose/fetchSourceType/randomizeCompose/isolatedDeployment, loadServices/loadMountsByService, getDefaultCommand, search, readLogs, refreshToken, move.
31. **Server** (6 / 18, **12 missing**): all/allForPermissions/count, **setup/setupWithLogs/setupMonitoring** (parity blocker), validate, security, remove, update, withSSHKey, buildServers, getDefaultCommand, getServerTime, publicIp, getServerMetrics.
32. **Docker** (8 / 12, **4 missing**): killContainer, removeContainer, getConfig, getContainers/getContainersByAppNameMatch/getContainersByAppLabel/getStackContainersByAppName/getServiceContainersByAppName, uploadFileToContainer.
33. **Backup** (4 / 13, **9 missing**): all 7 manualBackup* endpoints (Postgres/MySql/Mariadb/Mongo/Libsql/Compose/WebServer), **restoreBackupWithLogs**, listBackupFiles.
34. **Postgres** (9 / 17, **8 missing** — same shape applies to mysql/mariadb/mongo/redis/libsql for **~48 missing across the 6 DB routers**): deploy/deployWithLogs, changeStatus/changePassword/rebuild, reload/readLogs/move, start/stop, search.
35. **Settings** (2 / 53, **51 missing — by far the worst gap**): every cleanup/Traefik/GPU/health/version/log/request/domain/WebSocket/stats/monitoring procedure plus all settings mutations.
36. **Deployment** (2 / 9, **7 missing**): all/allByCompose/allByServer/allCentralized, queueList, killProcess/removeDeployment, readLogs.
37. **Notification** (6 / 41, **35 missing**): every per-provider CRUD+test (Slack/Discord/Email/Telegram/Gotify/Ntfy/Mattermost/Lark/Teams/Pushover/Resend/Custom × CRUD + test = 12×3 = 36), webhook receiver, provider discovery.
38. **Provider routers** (3 entire routers, ~15 procedures): `bitbucket`, `gitea`, `gitlab` — clients exist in `oxploy-providers`, no router layer.
39. **Audit-log router** — entity exists, no router, no middleware writing rows.
40. **Custom-role router** — beyond built-in Owner/Admin/Member.

**Verified total gap: ~250+ procedures across the 9 surveyed routers alone.** The "78" estimate in earlier audits undercounted by ~3×.

### Tier 5 — Feature gaps (Dokploy has, Oxploy doesn't — broader than endpoints)

41. **Patches stored but never applied** — `patch.rs` router is CRUD only (161 lines). The dokploy `services/patch-repo.ts` clones the repo and runs `git apply` via `execAsync`/`execAsyncRemote`. Oxploy's deploy pipeline never invokes this. The patch entity is dead data.
42. **Email templates** — dokploy ships **9 React Email templates** (`build-failed`, `build-success`, `database-backup`, `docker-cleanup`, `dokploy-backup`, `dokploy-restart`, `invitation`, `verify-email`, `volume-backup`) under `packages/server/src/emails/emails/`. Oxploy has `lettre` set up (`channels/email.rs`) but **zero templates** — `minijinja` listed in CLAUDE.md is not used in any crate.
43. **CDN provider detection** — dokploy `services/cdn.ts` recognises Cloudflare/CloudFront IP ranges and warns users when their domain points to a CDN. Oxploy has no equivalent. Routine misconfiguration.
44. **Permission resolver service** — dokploy `services/permission.ts` returns a per-user/-org permission map by combining better-auth statements + license validation. Oxploy has `Action`/`ResourceType`/`Permission` enums in `oxploy-domain::permissions` (660 lines) but no resolver service that combines them with role assignments and exposes `can(user, action, resource)` to handlers. Even if Tier 2 #7 (RBAC enforcement) gets done, there's no API for it.
45. **Enterprise resource gating** — dokploy distinguishes `enterpriseOnlyResources` (volume/deployment/envVars/server/registry/certificate/backup/etc.) — for static roles, permission checks on these resources are bypassed; only checked when using custom roles + valid license. Oxploy's RBAC has no enterprise gating concept.
46. **3 missing notification events** — `build-success`, `dokploy-backup` (control-plane self-backup), `dokploy-restart`.
47. **5 missing notification channels** — Lark, Mattermost, Teams, Pushover, Resend (entities exist, channel impls don't).
48. **Server provisioning** — SSH-driven Docker + Traefik install scripts (`setup/server-setup.ts` + `setup/setup.ts` partial-equivalent in `oxploy-cli/src/setup.rs` for *local* swarm; remote provisioning over SSH is not implemented).
49. **Docker registry auth in builds** — `registry_id` not connected to Docker pull/push auth.
50. **Preview deployments** — PR webhook → ephemeral env → cleanup lifecycle.
51. **Monitoring alert thresholds** — CPU/memory → notification dispatch (the `ServerThreshold` event has no producer).
52. **Access log parsing** — replace mock UI with real Traefik log ingestion (`utils/access-log/`).
53. **Watch-paths trigger** — file-pattern → redeploy (`utils/watch-paths/should-deploy.ts`).
54. **Environment/project duplication** — clone flows.
55. **Per-app Traefik middleware/redirect/security** — config generation incomplete.
56. **One-click template marketplace** — engine done; remote registry sync + browser UI missing.

### Tier 5b — Critical infra gap underlying many of the above

57. **`execAsyncRemote` (SSH-tunneled shell exec)** — dokploy's `utils/process/execAsyncRemote` is invoked **44 times** across backup, deploy, patch-repo, server-setup, cluster, restore, monitoring-setup. Without an oxploy equivalent, none of these features can run against remote servers. This is broader than "no remote Docker" — every shell command (mysqldump, pg_dump, curl, sh -c) needs SSH-tunnelled execution to support multi-server fleets. Build a `oxploy-infra::ssh::exec_remote(server, cmd) -> output` and route all current `tokio::process::Command` calls through a `ProcessExecutor` trait that picks local vs remote.

### Tier 6 — Admin SPA fixes & gaps

58. **Replace AccessLogs mock with real backend** — paired with #52.
59. **Connect 3 unused WebSocket endpoints** — `docker-container-logs` (Docker.svelte uses HTTP fetch), `docker-stats-monitoring` (Monitoring.svelte polls every 15s), `drawer-logs` (no consumer).
60. **Wire SourceProviderForm** — repo picker, branch picker, provider selector, ZIP upload (all `gitSourceApi.*` methods exist but unused).
61. **Build type selector in ApplicationDetail** — currently shows a badge with no way to change.
62. **Docker resource config UI** — CPU/RAM limits, health checks, restart policies, capabilities, privileged toggle.
63. **Make WebServer settings editable** — currently disabled inputs.
64. **Cluster join/leave UI** — methods exist; no buttons.
65. **Zod validation across forms** — only `Login.svelte` uses Zod; 10+ other forms use ad-hoc `if` guards.
66. **2FA in sidebar nav** — route exists, no nav entry.
67. **Missing pages**: `requests`, `traefik`, accept-invitation, per-server settings, audit-logs settings (see §17 table).

### Tier 7 — Cloud / enterprise (gate behind `cfg(feature = "cloud")`)

68. SSO router + page (OIDC/SAML)
69. Audit-log middleware + UI
70. License-key router + page
71. Whitelabeling router + page
72. Stripe billing + invoices
73. Custom-role router + UI
74. GPU passthrough (`utils/gpu-setup.ts` equivalent)
75. HubSpot tracking (`utils/tracking/hubspot.ts`)
76. Distributed tracing (OTLP/Jaeger/Zipkin)
77. CLI commands: `reset-password`, `reset-2fa`, `wait-for-db`, `openapi`, `doctor`

### Tier 8 — Codebase convention violations (CLAUDE.md `docs/rust-conventions.md`)

These are project-policy violations, separate from feature parity. All verified empirically.

78. **`#![deny(unsafe_code)]` missing in 11 of 14 crates** — only `oxploy-domain`, `oxploy-auth`, `oxploy-jobs` have it. Rule #1 says every crate.
79. **No body size limits on any route** — `DefaultBodyLimit`/`RequestBodyLimit` not used anywhere in `oxploy-api`. Rule #12.
80. **5.7% tracing coverage** — only 13 of 226 public async handlers carry `#[instrument]`. Rule #8 says every public async fn.
81. **590 `unwrap()`/`expect()` outside tests** — wholesale violation of rule #4 ("No `unwrap()`/`expect()` outside tests and startup").

### Oxploy ahead of Dokploy (do not regress)

These are oxploy-specific improvements not present in dokploy. Treat as enhancements to preserve.

- **Multi-proxy backend** — `oxploy-proxy` defines a `ReverseProxy` trait with two implementations: `oxploy-traefik` and `oxploy-caddy`. Dokploy is Traefik-only.
- **`oxploy setup` CLI command** — provisions Docker Swarm + overlay network + data dirs in one idempotent command (separate from `setup-admin`). Maps to dokploy's `setup/setup.ts` orchestrator.
- **Custom auth stack** — argon2id (vs dokploy's bcrypt), explicit lockout/banning/impersonation/recovery modules instead of relying on better-auth.
- **AES-256-GCM encryption module** — exists in oxploy, not in dokploy at all (dokploy stores secrets plaintext too — but with worse password hashing). Currently unwired (Tier 2 #8) but library-ready.
- **Notification channel entities** split per-channel (Slack/Discord/Telegram/Email/Gotify/Ntfy/Webhook/Lark/Mattermost/Teams/Pushover/Resend each have their own row schema), vs dokploy's single discriminated `notification` table. Cleaner; only the impls need filling.
- **42 ULID newtype wrappers** in `oxploy-domain::id` vs dokploy's bare strings. Type-safety win; don't unwind it.

---

## Crate-by-Crate Status

| Crate | Status | Notes |
|-------|--------|-------|
| `oxploy-cli` | Good | serve / migrate / setup-admin / config; missing reset-password, reset-2fa, wait-for-db, openapi, doctor |
| `oxploy-api` | Mostly done | 42 routers + 3 extras + 6 WS; ~250+ procedure gap in core routers, ~275 total audited missing procedures (Tier 4 + §24) |
| `oxploy-domain` | Done | enums, entities, RBAC, compose/*, env, swarm, traefik |
| `oxploy-infra` | Mostly done | Docker (no SSH-tunnel), SSH (no host-key check), Git, S3, DB services, 63 entities, 11 migrations |
| `oxploy-jobs` | **Partial — blocker crate** | deploy/build/backup/cleanup work; **restore missing**, **cron stub**, **startup recovery missing** |
| `oxploy-auth` | Mostly done | password/session/rbac/api_key/totp/encryption/banning/lockout/recovery/reset/impersonation/ws_auth/oauth (types only); RBAC enforced nowhere, sessions in-memory, encryption unwired |
| `oxploy-providers` | Done (clients) / Missing (routers) | github/gitlab/gitea/bitbucket clients exist; only github router exists in `oxploy-api` |
| `oxploy-traefik` | Done | writer / setup / labels / reader |
| `oxploy-monitoring` | Done | container_watcher / health / metrics / storage; no alert-threshold dispatch |
| `oxploy-notifications` | Partial | 7/12 channels, 5/8 events |
| `oxploy-templates` | Engine done | no remote registry sync, no marketplace UI |
| `oxploy-proxy` | Done (NEW) | `ReverseProxy` trait — multi-proxy abstraction (oxploy ahead of dokploy) |
| `oxploy-caddy` | Done (NEW) | Caddy implementation of `ReverseProxy` — alternative to Traefik |
| `oxploy-test-support` | Good | containers / db / helpers / fixtures |

---

## 21. Deep Audit: Critical Code Issues (Line-by-Line Review)

### 21.1 Fake Pagination (Systemic)

**Severity: HIGH** — All list endpoints load ALL records into memory, then slice.

Every router with pagination does:
```rust
let all = Entity::find().all(&db).await?;
let total = all.len() as i64;
let items = all.into_iter().skip(offset).take(limit).collect();
```

Affected routers: `application.rs`, `compose.rs`, `deployment.rs`, `server.rs`, `docker.rs`, `backup.rs`, `notification.rs`, `domain.rs`, `environment.rs`, `project.rs`, and all database adapters (10 routers × 11 endpoints each).

**Fix:** Use `Entity::find().offset(offset).limit(limit).count().all()` with SeaORM's cursor pagination.

### 21.2 Zero RBAC Enforcement

**Severity: HIGH** — Any authenticated user can perform any action.

All router handlers extract `_auth: AuthUser` (underscore = unused) but never check permissions:
```rust
pub async fn delete(Path(id): Path<String>, _auth: AuthUser, State(db): ...) {
    // No permission check — any logged-in user can delete any resource
}
```

`oxploy-auth::rbac` defines Owner/Admin/Member roles with permission checks, but they are NEVER called from any router.

**Fix:** Add `auth.require_permission(Resource::Application, Action::Delete)?` to every handler.

### 21.3 In-Memory Sessions Only

**Severity: HIGH** — Sessions lost on server restart.

`oxploy-auth::session::InMemorySessionStore` uses `Mutex<HashMap>`. No database-backed `SessionStore` implementation exists. Note: `auth_service::create_session()` does persist sessions to the DB, but `validate_session()` only reads from the in-memory store — so sessions are still lost on restart.

**Fix:** Implement `DbSessionStore` using SeaORM against the `session` entity.

### 21.4 `updated_at` Returns `created_at` (6 routers)

**Severity: MEDIUM** — Bug in list handlers.

```rust
// application.rs:51, compose.rs:48, notification.rs:34, server.rs:47, schedule.rs:46, project.rs:32
updated_at: m.created_at,
```

The response serialization maps `created_at` to both `created_at` and `updated_at` fields in 6 routers. Note: `postgres.rs` does NOT have this bug (its response struct has no `updated_at` field).

### 21.5 Docker Client: New Connection Per Request

**Severity: MEDIUM** — `docker.rs` creates a new `DockerClient` per HTTP request instead of using the shared `AppState.docker` pool.

```rust
pub async fn list_containers(State(_state): State<AppState>) {
    let client = DockerClient::connect("/var/run/docker.sock")?; // NEW connection every time
}
```

**Fix:** Use `State(state): State<AppState>` and `state.docker.clone()`.

### 21.6 Notification Update Ignores Fields

**Severity: MEDIUM** — `notification.rs` `update_notification` handler only updates the name field, ignoring all other notification config (webhook URL, channel, etc.).

### 21.7 Traefik Path Inconsistency (Three-Way Split)

**Severity: HIGH** — `/etc/dokploy` vs `/etc/oxploy` path split across 8+ files.

| Location | Path Used |
|----------|-----------|
| `deploy.rs` (jobs) | `/etc/oxploy/traefik/dynamic` |
| `writer.rs` (traefik crate) | `/etc/dokploy/traefik` |
| `ws.rs` (API) | `/etc/dokploy` (data dir) |
| `github.rs` (API) | `/etc/dokploy/logs/...` |
| `storage.rs` (monitoring) | `/etc/dokploy/monitoring` |
| `domain/constants.rs` | `/etc/oxploy` |
| `domain/path.rs` | `/etc/oxploy` |
| `traefik/lib.rs` | `/etc/oxploy/traefik` (Docker mount) |

Traefik, monitoring, and WebSocket code read/write from different roots. Data loss or unreachable configs result.

### 21.8 Gitea Hardcoded URL

**Severity: LOW** — `deploy.rs:505` has `gitea.example.com` hardcoded for Gitea clone URLs instead of reading from the provider config.

### 21.9 Compose Stop Discards Errors

**Severity: MEDIUM** — Compose **stop** handler (`compose.rs:282-293`) uses `let _ =` discarding Docker command errors, then unconditionally sets DB status to `Idle`. If the stop fails, the DB is now wrong.

Note: The compose **deploy** handler in `jobs/deploy.rs` correctly checks `output.status.success()` and returns `JobError::DeployFailed` on failure — this one does NOT discard errors.

### 21.10 CORS Permissive

**Severity: HIGH** — `oxploy-api/src/lib.rs:27` uses `CorsLayer::permissive()`, allowing any origin to call the admin API with credentials. For an admin panel, this should restrict to known origins.

### 21.11 `unreachable!()` in Production Code

**Severity: MEDIUM** — `traefik/setup.rs:272` has `unreachable!("just created a mapping")` which will panic the process if the HashMap lookup fails after insertion. Violates Rust convention rule #4 (no unwrap/expect outside tests).

### 21.12 Deployment Status Stuck on "Running" Forever

**Severity: MEDIUM** — `application.rs:346` uses `let _ =` on a deployment status update inside a spawned task's error branch. If the status update itself fails, the deployment stays "Running" permanently, blocking future deploys via the advisory lock.

### 21.13 Hardcoded `organization_id` in Notifications

**Severity: MEDIUM** — `notification.rs:114` hardcodes `organization_id = "default"` with a `TODO: from auth context` comment. All notifications are assigned to org "default" regardless of the authenticated user's org.

### 21.14 Argon2id Parameters Rely on Crate Defaults

**Severity: LOW** — `password.rs:29` uses `Argon2::default()` instead of explicitly setting OWASP-recommended params (m=19456, t=2, p=1). The defaults currently match, but a future crate upgrade could silently change them. Should be explicit.

---

## 22. Deep Audit: Security Findings

| # | Issue | Severity | Location | Detail |
|---|-------|----------|----------|--------|
| 1 | Password reset returns URL | **HIGH** | `auth.rs` reset handler | Password reset endpoint returns the full reset URL in the response body. An attacker intercepting the response can use the token. Code comment says "For now return it for testing." |
| 2 | DB credentials in plaintext | **HIGH** | `postgres.rs`, `mysql.rs`, etc. | Database passwords are stored unencrypted in the `env` JSON column. |
| 3 | SSH host key verification disabled | **HIGH** | `ssh::client` | `check_server_key` callback always returns `true`, making all SSH connections vulnerable to MITM attacks. |
| 4 | Encryption implemented but NOT wired | **HIGH** | All entities with secrets | `oxploy-auth/src/encryption.rs` has working AES-256-GCM `encrypt()`/`decrypt()` functions, but zero production code calls them. `OXPLOY_DATA_KEY` is referenced in a comment only — never read at runtime. All secrets stored plaintext in DB. |
| 5 | No rate limiting on auth endpoints | **MEDIUM** | `auth.rs` | `tower_governor` is in `Cargo.toml` but never imported, configured, or applied. The `RateLimited` error variant is dead code. |
| 6 | CORS allows any origin | **HIGH** | `api/lib.rs:27` | `CorsLayer::permissive()` allows all origins. Admin panel should restrict to known domains. |
| 7 | Cookie not SameSite=Strict | **LOW** | Session config | Cookie is `SameSite=Lax` per spec, but for an admin panel `Strict` would be more appropriate. |

---

## 23. Deep Audit: Admin SPA Bugs & Gaps

### 23.1 Mock Data Pages (Line-by-line review of all 30 admin SPA pages + API client)

| Page | Issue | Severity |
|------|-------|----------|
| `AccessLogs.svelte` | **Entirely mock** — hardcoded `mockLogs` array, no API call, service filters hardcoded | HIGH |
| `Monitoring.svelte` | Network chart uses `memory` and `disk * 0.3` instead of `network_in_mb`/`network_out_mb` from API | MEDIUM |

### 23.2 API Client Methods Defined But Never Called

| Method | Location | Impact |
|--------|----------|--------|
| `organizationsApi.*` (5 methods) | `client.ts:179-198` | Entire org management namespace unused |
| `gitSourceApi.getRepositories()` | `client.ts:801` | SourceProviderForm uses text input instead of dropdown |
| `gitSourceApi.getBranches()` | `client.ts:810` | Branch is a text input instead of populated dropdown |
| `gitSourceApi.saveGithub/saveGitlab()` | `client.ts:820-830` | Provider save uses generic `applicationsApi.update()` |
| `gitSourceApi.uploadZip()` | `client.ts:840` | Upload tab only does `console.log("File selected")` |
| `serverSettingsApi.update()` | `client.ts` | WebServer page is entirely read-only with disabled inputs |
| `clusterApi.join()/leave()` | `client.ts` | Cluster page has no join/leave UI |

### 23.3 WebSocket Endpoints Not Connected

| Backend Endpoint | Admin Status | Used In |
|-----------------|-------------|---------|
| `/ws/terminal` | Connected | Terminal.svelte |
| `/ws/listen-deployment/{id}` | Connected | DeploymentLogs.svelte |
| `/ws/docker-container-terminal/{id}` | Connected | Docker.svelte |
| `/ws/docker-container-logs/{id}` | **NOT connected** | Docker.svelte uses HTTP fetch instead |
| `/ws/listen-docker-stats-monitoring/{id}` | **NOT connected** | Monitoring.svelte uses 15s polling |
| `/ws/drawer-logs` | **NOT connected** | No component references it |

### 23.4 Property Name Bugs

| Page | Bug | Fix |
|------|-----|-----|
| `Deployments.svelte:208,213` | Uses `deployment.startedAt`/`finishedAt` (camelCase) | Should be `started_at`/`finished_at` (snake_case) |
| `Deployments.svelte:186` | References `deployment.isPreviewDeployment` | Not in `Deployment` interface |
| `Environment.svelte:361` | `composeApi.create({ project_id: envId })` | `envId` is environment ID, not project ID |

### 23.5 Hardcoded Values

| Page | Issue |
|------|-------|
| `DashboardLayout.svelte:131-132` | User info hardcoded to "admin" / "admin@oxploy.com" |
| `SourceProviderForm.svelte` | Provider account is text input, not populated from gitProvidersApi |
| `Destinations.svelte:17` | Create form missing `access_key` and `secret_key` fields |

### 23.6 Missing Form Validation (No Zod)

Only `Login.svelte` uses Zod. All other forms (Projects, Servers, SSH Keys, Git Providers, Notifications, Destinations, Environment, ApplicationDetail, Profile, DatabaseDetail) use inline `if` guards that only disable the submit button with no error messages.

### 23.7 Environment Variables Not Loaded

`ApplicationDetail.svelte:104` initializes `envVars = {}` and never fetches existing values from the API. Users see "No environment variables configured" even when the app has env vars set server-side.

---

## 24. Deep Audit: Missing Backend Endpoints (~275)

### Priority Routers — verified counts (replaces prior estimates)

| Router | Dokploy procedures | Oxploy HTTP routes | Missing | Notes |
|--------|--------------------|--------------------|---------|-------|
| `application.ts` | **31** | 6 | **25** | per-provider git connectors, deploy/cancel/clean-queues/kill-build, refresh-token, traefik-config, monitoring, logs, search, move |
| `compose.ts` | **31** | 5 | **26** | template subsystem entirely missing (deployTemplate/templates/getTags/processTemplate/previewTemplate/import), per-provider git, deploy/cancel, getConvertedCompose, randomizeCompose, isolatedDeployment, loadServices, getDefaultCommand |
| `server.ts` | **18** | 6 | **12** | setup/setupWithLogs/setupMonitoring (parity blocker), validate, security, withSSHKey, buildServers, getServerTime, publicIp, getServerMetrics |
| `docker.ts` | **12** | 8 | **4** | killContainer, removeContainer, container introspection (5 variants), uploadFileToContainer |
| `backup.ts` | **13** | 4 | **9** | manualBackup × 7 engines + restoreBackupWithLogs + listBackupFiles |
| `postgres.ts` (representative for all 6 DBs) | **17** | 9 | **8 each = ~48 across 6 DBs** | deploy/deployWithLogs, changeStatus/changePassword/rebuild, reload/readLogs/move, start/stop, search |
| `deployment.ts` | **9** | 2 | **7** | all/allByCompose/allByServer/allCentralized, queueList, killProcess, removeDeployment, readLogs |
| `notification.ts` | **41** | 6 | **35** | per-provider CRUD+test for 12 channels (Slack/Discord/Email/Telegram/Gotify/Ntfy/Mattermost/Lark/Teams/Pushover/Resend/Custom), webhook receiver, provider discovery |
| `settings.ts` | **53** | 2 | **51** | every cleanup/Traefik/GPU/health/version/log/request/domain/WebSocket/stats/monitoring procedure plus all settings mutations — single largest gap |
| **Subtotal (9 routers)** | **~225** | ~48 | **~225** | |

Plus the 3 entirely-missing provider routers (`bitbucket`, `gitea`, `gitlab`) = ~15 procedures, the 5 enterprise routers = ~25, audit-log + custom-role = ~10. **Real grand total: ~275 missing procedures across the surveyed surface.** Prior "~78" estimate undercounted by **~3.5×**.

---

## 25. Deep Audit: Dokploy UI Features Missing in Oxploy

### Application Detail Page

| Dokploy Feature | Oxploy Status |
|----------------|---------------|
| Build type selector (dropdown) | Missing — shows badge only |
| Docker resource limits (CPU/RAM) | Missing |
| Health check configuration | Missing |
| Restart policy config | Missing |
| Container capabilities | Missing |
| Privileged mode toggle | Missing |
| File upload to container | Missing |
| Repository picker (from provider API) | Missing — text input |
| Branch picker (from provider API) | Missing — text input |
| Deploy logs with WebSocket streaming | Missing |
| Build logs with streaming | Missing |
| Environment variable import (.env file) | Missing |
| Volume management UI | Partial |

### Compose Detail Page

| Dokploy Feature | Oxploy Status |
|----------------|---------------|
| Compose file syntax validation | Missing |
| Compose name randomization toggle | Missing |
| Service dependency graph | Missing |
| Environment variable resolver UI | Missing |
| YAML editor with schema validation | Partial — plain textarea |

### Docker Page

| Dokploy Feature | Oxploy Status |
|----------------|---------------|
| Container logs (WebSocket streaming) | Missing — uses HTTP fetch |
| Container resource usage | Missing |
| Image pull with progress | Missing |
| Volume browser | Missing |
| Network inspect | Missing |
| Prune dialog | Missing |

### Settings Pages

| Dokploy Feature | Oxploy Status |
|----------------|---------------|
| Server setup automation (SSH) | Missing |
| Server resource monitoring | Missing |
| Cluster join/leave actions | Missing |
| Web Server config save | Missing — read-only |
| Notification test-all | Missing |
| Certificate auto-renewal | Missing |

---

## 26. Deep Audit: Backend Infra Gaps

| # | Issue | Severity | Detail |
|---|-------|----------|--------|
| 1 | No remote Docker (SSH tunnel) | HIGH | DockerClient only supports Unix socket and TCP. No SSH-tunneled remote Docker for server deployments. |
| 2 | **No remote shell exec (`execAsyncRemote`)** | **HIGH** | Dokploy invokes `execAsyncRemote` 44× across backup/deploy/patch-repo/server-setup/cluster/restore/monitoring-setup. Oxploy uses `tokio::process::Command` ad-hoc with no SSH-tunnelled equivalent. Multi-server fleets cannot run any shell-side logic. |
| 3 | SSH host key verification disabled | HIGH | `check_server_key` always returns `true`. All SSH connections vulnerable to MITM. |
| 4 | 3/6 builders return `UnsupportedBuildType` | MEDIUM | Railpack, Heroku, Paketo are stubs. |
| 5 | Encryption implemented but not wired | HIGH | `oxploy-auth/src/encryption.rs` has working AES-256-GCM, but zero production code calls it. `OXPLOY_DATA_KEY` never read at runtime. All secrets stored plaintext in DB. |
| 6 | Scheduler is empty stub | HIGH | Equivalent of dokploy `apps/schedules` (BullMQ + 3 workers + cron). 50-line stub. |
| 7 | **Patches stored but never applied** | HIGH | `patch.rs` (161 lines) is CRUD only. Dokploy's `services/patch-repo.ts` clones the repo, runs `git apply`, then deploys. Oxploy's deploy pipeline never invokes any patch logic. The patch entity is dead data. |
| 8 | Backup dump→S3 pipeline functional | LOW | Backup job is fully implemented (4 DB backends, S3 upload, rotation). |
| 9 | Restore subsystem missing entirely | HIGH | Dokploy `utils/restore/` has 7 engines. Oxploy has 0. |
| 10 | Traefik middleware generation incomplete | MEDIUM | Per-app middleware/redirect/security config not generated. |
| 11 | No server provisioning | MEDIUM | No SSH-based Docker/Traefik installation scripts. |
| 12 | OAuth token exchange not implemented | LOW | `oauth.rs` has types only, no HTTP client for provider token exchange. |
| 13 | **No email templates** | MEDIUM | Dokploy ships 9 React Email templates. Oxploy has `lettre` set up; `minijinja` (planned in CLAUDE.md) is not used; **zero templates exist**. |
| 14 | **CDN provider detection missing** | LOW | Dokploy `services/cdn.ts` warns when domain points to Cloudflare/CloudFront IP. Oxploy: not implemented. |
| 15 | **Permission resolver service missing** | HIGH | `oxploy-domain::permissions` has Action/ResourceType/Permission enums (660 lines) but no `services::permission` equivalent that resolves a user's effective permissions for a request. RBAC enforcement (Tier 2 #7) needs this first. |
| 16 | **Enterprise resource gating missing** | LOW | Dokploy `enterpriseOnlyResources` set + `hasValidLicense` bypass — oxploy RBAC has no analogue. Required if oxploy ever ships an enterprise tier. |
| 17 | No ACME/Let's Encrypt client (oxploy-side) | LOW | Traefik handles ACME natively via the static config oxploy generates — not a real gap, just clarifying. |

---

## Overall Assessment

**The shape is right; the load-bearing pieces aren't.** Oxploy reproduces dokploy's data model (63 entities ↔ 41 schemas, with extras), router surface (42 of 48), and most of the deploy pipeline. But the things that turn that surface into a working platform — restore, cron, startup recovery, remote Docker, RBAC enforcement, encrypted secrets at rest, real session persistence — are absent or stubs. You can fork it, run `cargo build`, click around, and demo a deployment to localhost. You cannot operate it as a Dokploy replacement.

### What's actually solid
- Domain layer: entities, RBAC definitions, env resolver, swarm specs, traefik types, ULID newtypes
- Deploy job for application + compose (advisory lock, env resolve, git clone, build, Swarm create/update, Traefik write)
- Backup pipeline (dump → S3 → rotate)
- WebSocket endpoints (all 6 work; admin only consumes 3)
- Auth primitives (argon2id, TOTP, recovery codes, lockout, banning, impersonation — and an unused encryption module)
- Notifications transport layer (7 channels make real HTTP/SMTP)
- Admin SPA shape (30 pages with real API binding, 8 E2E specs)

### What's structurally missing (Tier 1)
- **Restore** — backups go in, never come out
- **Cron** — schedules exist as DB rows; nothing fires them
- **Startup recovery** — one bad deploy + one restart = permanently locked server
- **Remote Docker** — single-host only
- **3 stub builders** — silent runtime failure if a user picks them

### What's broken by default (Tier 2)
- **Sessions in memory** — every restart logs everyone out
- **RBAC unenforced** — any logged-in user can do anything (204/213 handlers throw away the auth context)
- **Secrets plaintext in DB** — the encryption module is finished and uncalled
- **CORS permissive** — any origin, with credentials
- **No rate limiting** — `tower_governor` is a dep but unused
- **Pagination loads entire tables**

### Effort estimate (cumulative)
| Tier | Scope | Estimated | Cumulative |
|------|-------|-----------|------------|
| 1 | Parity blockers (restore, cron, startup, remote Docker, builders) | 4–5 weeks | 5w |
| 2 | Security & correctness | 2–3 weeks | 8w |
| 3 | Critical bugs | 1 week | 9w |
| 4 | ~275 missing procedures | 8–12 weeks | 18w |
| 5 | Feature gaps (events, alerts, access logs, watch-paths, registry auth, preview, templates) | 3 weeks | 21w |
| 6 | Admin SPA gaps & polish | 1–2 weeks | 22w |
| 7 | Cloud / enterprise (cfg-gated, optional for OSS) | n/a | — |

**Working estimate: ~13 weeks to "you could replace Dokploy with this for a single-team self-host" if Tier 4 scope is trimmed. With current verified endpoint gap (~275 procedures), expect ~22 weeks to multi-tenant/multi-server parity, enterprise/cloud gated separately.**
