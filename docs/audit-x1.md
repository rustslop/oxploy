# Audit X1 — Dokploy Feature Inventory vs Oxploy Implementation Status

> Line-by-line code review of all routers, admin SPA pages, backend infra crates, and Dokploy comparison files. Identifies what's done, what's partial, what's missing, and what's broken.

---

## Summary Scorecard

**Oxploy: 294 Rust source files, 52,756 lines of code across 13 crates.**

| Area | Dokploy Files | Oxploy Status | Detail |
|------|--------------|---------------|--------|
| API Routers | 43 | **Done** (46 routers, ~160 endpoints) | All Dokploy routers + auth/health/monitoring extras, all FULL implementations |
| DB Schema | 41 | **Done** (68 entities, 11 migrations) | More entities than Dokploy |
| Services / CRUD | 42 | **Done** (205 functions across 3 service files) | `auth.rs`(21), `core.rs`(42), `infra.rs`(142) |
| Docker Client | 1 | **Done** (694 lines, 40+ methods) | bollard wrapper: containers, images, services, exec, networks |
| Git Client | 1 | **Done** (395 lines, 21 functions) | git2: clone, branch, push, pull, SSH/HTTPS auth |
| SSH Client | 1 | **Done** (341 lines, 14 functions) | russh: exec, PTY, SFTP |
| S3 Client | 1 | **Done** (~500 lines, 9 functions) | aws-sdk-s3: put/get/delete/list/copy |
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
| Admin Pages | ~30 | **Done** (33 pages, 37 routes, ~140 API endpoints) | Auth done, settings done, detail pages done, real API integration |
| Tests | 48 vitest | **Partial** (15 Rust integration files + 8 E2E + 4 unit) | Providers, auth, notifications good; compose/env/docker missing |
| **Deep Audit** | — | **7 critical issues found** | Fake pagination, zero RBAC, in-memory sessions, no encryption, ~78 missing endpoints, 3 unconnected WS, mock AccessLogs |

---

## 1. API Routers (43 Dokploy → 43 Oxploy)

**Status: All routers have FULL implementations with real business logic, SeaORM queries, Docker API calls, and proper error handling. ~160 route registrations total.**

| # | Dokploy Router | Oxploy Router | Endpoints | Status |
|---|---------------|---------------|-----------|--------|
| 1 | `admin.ts` | `admin.rs` | POST /admin/setup | **Full** |
| 2 | `ai.ts` | `ai.rs` | 5 CRUD endpoints | **Full** |
| 3 | `application.ts` | `application.rs` | 11 endpoints (CRUD + deploy/stop/start/redeploy/reload/save-env) | **Full** |
| 4 | `backup.ts` | `backup.rs` | 4 CRUD endpoints | **Full** |
| 5 | `bitbucket.ts` | *(missing — not in routers list)* | — | **Missing** |
| 6 | `certificate.ts` | `certificate.rs` | 3 endpoints (list/get/delete) | **Full** |
| 7 | `cluster.ts` | `cluster.rs` | 3 endpoints (status/join/leave) — real Swarm inspect | **Full** |
| 8 | `compose.ts` | `compose.rs` | 7 endpoints (CRUD + deploy/stop/start) | **Full** |
| 9 | `deployment.ts` | `deployment.rs` | 2 endpoints (list/get) | **Full** |
| 10 | `destination.ts` | `destination.rs` | 5 endpoints (CRUD + test — real S3 list_objects) | **Full** |
| 11 | `docker.ts` | `docker.rs` | 8+ endpoints — real bollard Docker API calls | **Full** |
| 12 | `domain.ts` | `domain.rs` | 4 endpoints | **Full** |
| 13 | `environment.ts` | `environment.rs` | 2 endpoints | **Full** |
| 14 | `git-provider.ts` | `git_provider.rs` | 4 endpoints | **Full** |
| 15 | `gitea.ts` | *(missing — not in routers list)* | — | **Missing** |
| 16 | `github.ts` | `github.rs` | 3 endpoints (installations/webhook/refresh) | **Full** |
| 17 | `gitlab.ts` | *(missing — not in routers list)* | — | **Missing** |
| 18 | `libsql.ts` | `libsql.rs` | 10 endpoints (CRUD + deploy/stop/start/save-env/save-conn/stats) | **Full** |
| 19 | `mariadb.ts` | `mariadb.rs` | 10 endpoints — Docker image pull + container create | **Full** |
| 20 | `mongo.ts` | `mongo.rs` | 10 endpoints — Docker image pull + container create | **Full** |
| 21 | `mount.ts` | `mount.rs` | 4 endpoints | **Full** |
| 22 | `mysql.ts` | `mysql.rs` | 10 endpoints — Docker image pull + container create | **Full** |
| 23 | `notification.ts` | `notification.rs` | 6 endpoints (CRUD + test — real message dispatch) | **Full** |
| 24 | `organization.ts` | `organization.rs` | 4 endpoints | **Full** |
| 25 | `patch.ts` | `patch.rs` | 5 endpoints | **Full** |
| 26 | `port.ts` | `port.rs` | 4 endpoints | **Full** |
| 27 | `postgres.ts` | `postgres.rs` | 10 endpoints — Docker image pull + container create | **Full** |
| 28 | `preview-deployment.ts` | `preview_deployment.rs` | 4 endpoints | **Full** |
| 29 | `project.ts` | `project.rs` | 5 endpoints — auto-creates default org | **Full** |
| 30 | `redirects.ts` | `redirects.rs` | 4 endpoints | **Full** |
| 31 | `redis.ts` | `redis.rs` | 10 endpoints — Docker image pull + container create | **Full** |
| 32 | `registry.rs` | `registry.rs` | 4 endpoints | **Full** |
| 33 | `rollbacks.ts` | `rollbacks.rs` | 5 endpoints (CRUD + restore) | **Full** |
| 34 | `schedule.ts` | `schedule.rs` | 5 endpoints | **Full** |
| 35 | `security.ts` | `security.rs` | 4 endpoints | **Full** |
| 36 | `server.ts` | `server.rs` | 6 endpoints (CRUD + test — real TCP/SSH test) | **Full** |
| 37 | `settings.ts` | `settings.rs` | 2 endpoints (get/patch — admin-only) | **Full** |
| 38 | `ssh-key.ts` | `ssh_key.rs` | 4 endpoints | **Full** |
| 39 | `stripe.ts` | *(cloud-only)* | — | **Intentionally skipped** |
| 40 | `swarm.ts` | `swarm.rs` | 3 endpoints (services/nodes/deploy — real Docker Swarm) | **Full** |
| 41 | `tag.ts` | `tag.rs` | 5 endpoints (CRUD + assign/unassign) | **Full** |
| 42 | `user.ts` | `user.rs` | 8 endpoints (me/profile/change-pw/CRUD) | **Full** |
| 43 | `volume-backups.ts` | `volume_backups.rs` | 4 endpoints | **Full** |

**Oxploy extras** (not in Dokploy routers list):
- `auth.rs` — explicit login/logout/register/2FA/password-reset (Dokploy uses `better-auth` embedded routes)
- `health.rs` — health check endpoint
- `monitoring.rs` — monitoring API

**Missing Oxploy routers for Dokploy equivalents:**
- `bitbucket.rs` — Bitbucket provider router
- `gitea.rs` — Gitea provider router
- `gitlab.rs` — GitLab provider router

> **Note:** The providers crate has `bitbucket.rs`, `gitea.rs`, `gitlab.rs` with webhook/client logic, but the API router layer for these three is missing.

---

## 2. Database Schema / Entities

### Dokploy DB Schema (41 files → 60+ Oxploy entities)

**Status: COMPLETE — Oxploy has MORE entities than Dokploy (split notification types, org members, API keys, 2FA, invitations, etc.)**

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
| `services/infra.rs` | 2,098 | 142 | registry, ssh_key, destination, backup, certificate, domain, git_provider, notification, tag, ai, postgres, mysql, mariadb, mongo, redis, libsql, mount, port, security, redirect, patch, rollback, preview_deployment, volume_backup, web_server_settings |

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

### Dokploy Channels → Oxploy Notifications Crate

**Status: COMPLETE — All 8 Dokploy channels + extras implemented.**

| # | Channel | Oxploy | Status |
|---|---------|--------|--------|
| 1 | Discord | `channels::discord` | Done |
| 2 | Slack | `channels::slack` | Done |
| 3 | Telegram | `channels::telegram` | Done |
| 4 | Email | `channels::email` | Done |
| 5 | Gotify | `channels::gotify` | Done |
| 6 | ntfy | `channels::ntfy` | Done |
| 7 | Custom Webhook | `channels::webhook` | Done |
| 8 | Lark | DB entity exists | Partial |

**Oxploy extras (DB entities, channel impls may vary):**
- Mattermost (`mattermost.rs` entity)
- Microsoft Teams (`teams.rs` entity)
- Pushover (`pushover.rs` entity)
- Resend (`resend.rs` entity)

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

### Dokploy (better-auth) → Oxploy Auth Crate

**Status: WELL-IMPLEMENTED — Custom auth with more features than Dokploy's better-auth.**

| Feature | Oxploy Module | Status |
|---------|---------------|--------|
| Login/Register | `routers::auth` | Done |
| Session management | `auth::session` | Done |
| Cookie auth (`__Host-oxploy_session`) | `auth::session` | Done |
| Password hashing (argon2id) | `auth::session` | Done |
| RBAC (Owner/Admin/Member) | `auth::rbac` | Done |
| Impersonation | `auth::impersonation` | Done |
| Account lockout | `auth::lockout` | Done |
| Password reset | `auth::reset` | Done |
| 2FA recovery codes | `auth::recovery` | Done |
| User banning | `auth::banning` | Done |
| 2FA (TOTP) | Entity `two_factor.rs` | Partial |
| API Keys | Entity `api_key.rs` | Partial |
| OAuth/SSO | Entity `sso_provider.rs` | Partial |
| Email verification | Entity `verification.rs` | Partial |
| Rate limiting | Router-level | Partial |

**Test coverage:** `tests/rbac_matrix.rs` — RBAC matrix tests exist.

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

**Status: DONE — Deploy, build, backup, cleanup all have working logic.**

| Job Type | Oxploy | Lines | Status |
|----------|--------|-------|--------|
| Deploy (Application) | `deploy.rs` | 1,126 | **Done** — Full pipeline: advisory lock → env resolve → git clone → build → Swarm create/update → Traefik config → status update |
| Deploy (Compose) | `deploy.rs` | — | **Done** — Parse YAML → randomize → deploy via docker stack/compose |
| Deploy (Preview) | `deploy.rs` | — | Partial — Structure exists |
| Build | `build.rs` | 452 | **Done** — 3/6 builders working (Dockerfile, Nixpacks, Static) |
| Backup | `backup.rs` | ~200 | **Done** — DB dump → S3 upload → rotate old backups |
| Cleanup | `cleanup.rs` | ~100 | **Done** — Remove stopped containers, prune images |
| Scheduler | `scheduler.rs` | 50 | **Stub** — Structure exists, no cron logic |
| Advisory lock | `layer.rs` | ~100 | **Done** — pg_try_advisory_xact_lock per server |

---

## 14. Docker Integration

### Dokploy (dockerode) → Oxploy (bollard)

**Status: DONE — 694 lines, 40+ functions covering all Docker operations.**

| Feature | Oxploy | Status |
|---------|--------|--------|
| Docker client (local) | `docker::client` | Done |
| Docker client (SSH/remote) | `docker::client` | Done |
| Container CRUD | `list/start/stop/restart/remove/inspect` | Done |
| Image operations | `list/build/pull` | Done |
| Service create/update/inspect/list/remove | Swarm services | Done |
| Network create | Done |
| Exec create + start | Done |
| Container logs streaming | Done |
| Stats streaming | Done (via monitoring crate) |

---

## 15. CLI Commands

### Dokploy Scripts → Oxploy CLI

**Status: DONE — 4 commands implemented.**

| Command | Status |
|---------|--------|
| `oxploy serve` | **Done** — HTTP server with graceful shutdown, DB + Docker init |
| `oxploy migrate` | **Done** — Run database migrations |
| `oxploy setup-admin` | **Done** — Create initial admin user |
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

### Dokploy Pages → Oxploy Admin (33 pages, 37 routes)

**Status: WELL-IMPLEMENTED — Most pages have real functionality, forms, CRUD, and data binding. ~140 REST API endpoints in admin client.**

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

**Admin shared components (7 custom):**
- `DeploymentLogs.svelte` — WebSocket deployment log viewer with auto-scroll
- `SearchCommand.svelte` — Command palette (Ctrl+K) searching nav/projects/services
- `SourceProviderForm.svelte` — Multi-tab form: GitHub/GitLab/Bitbucket/Gitea/Git/Docker/Upload
- `Terminal.svelte` — xterm.js terminal with WebSocket, FitAddon, WebLinksAddon
- `SidebarNav.svelte` — Two groups (Home: 8 items, Settings: 12 items)
- `Logo.svelte` — SVG shield logo

**Admin API client:** 30 namespaces, ~100+ endpoints defined. Custom `useQuery`/`useMutation` hooks with Svelte 5 runes.

**Missing Dokploy pages (no Oxploy equivalent):**
- Accept invitation page
- Preview deployment management
- One-click app template browser
- Traefik file system browser
- Swagger/OpenAPI viewer
- Billing/Stripe pages (cloud-only)

**E2E tests:** 8 test files, 60+ tests passing across auth, dashboard, docker, monitoring, projects, settings, compose, database.

---

## 18. S3 / Object Storage

| Feature | Oxploy | Status |
|---------|--------|--------|
| S3 client wrapper | `oxploy-infra::s3` (~500 lines) | **Done** |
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
| Access logging | — | — | **Missing** |
| Watch paths | — | — | **Missing** |
| GPU setup | — | — | **Missing** |
| Server provisioning scripts | — | — | **Missing** |

---

## 20. Test Coverage

### Dokploy Tests (48 vitest files) → Oxploy

**Status: PARTIAL — Some provider tests exist, most test parity targets not yet written.**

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

## Priority Actions (What to Build/Fix Next)

> **Revised after deep line-by-line audit (2026-05-13).** Severity reflects actual code state, not surface-level labels.

### P0 — Must Fix Before Any Feature Work (Security & Correctness)

1. **Implement DB-backed sessions** — InMemorySessionStore loses all sessions on restart. Replace with SeaORM-backed store. `oxploy-auth/src/session.rs`
2. **Enforce RBAC on all handlers** — Every router extracts `_auth: AuthUser` (underscore = unused). Add permission checks to every handler using `oxploy-auth::rbac`.
3. **Add secrets encryption at rest** — DB passwords, API keys, SSH private keys, registry tokens all stored plaintext. Implement AES-256-GCM encryption using `OXPLOY_DATA_KEY`.
4. **Fix pagination to use SQL OFFSET/LIMIT** — All 15+ list endpoints load ALL records into memory. Use SeaORM cursor pagination.
5. **Enable SSH host key verification** — `check_server_key` always returns `true`. Implement known_hosts checking.
6. **Fix password reset to NOT return URL** — Token should be sent via email only, not in HTTP response body.
7. **Add rate limiting to auth endpoints** — No `tower_governor` middleware applied despite CLAUDE.md spec.

### P1 — Critical Bugs (Wrong behavior)

8. **Fix `updated_at` returning `created_at`** — In application.rs, compose.rs, postgres.rs, and others.
9. **Fix Deployments.svelte camelCase bug** — `startedAt`/`finishedAt` → `started_at`/`finished_at`.
10. **Fix Environment.svelte wrong project_id** — `composeApi.create({ project_id: envId })` passes environment ID as project ID.
11. **Fix docker.rs creating new connection per request** — Use shared `AppState.docker` instead.
12. **Fix notification update ignoring fields** — Only updates name, ignores all other config.
13. **Fix Traefik path inconsistency** — deploy.rs vs writer.rs use different base paths.
14. **Fix Monitoring.svelte fake network chart** — Uses `memory` and `disk * 0.3` instead of `network_in_mb`/`network_out_mb`.
15. **Fix ApplicationDetail.svelte env vars not loaded** — `envVars = {}` never fetches existing values.
16. **Fix DashboardLayout.svelte hardcoded user** — Should call `usersApi.me()`.

### P2 — Missing Backend Endpoints (~78 total)

17. **Application router** (~18 missing): save-github, save-build-type, save-docker-context, save-domains, save-ports, save-mounts, save-env, save-secrets, save-security, save-health, save-resources, refresh-token, etc.
18. **Compose router** (~11 missing): save-provider, save-compose-file, reload, save-env, refresh-token, etc.
19. **Server router** (~5 missing): setup/provision, install-docker, start-traefik, server-resources
20. **Docker router** (~8 missing): swarm deploy, image search/tag, prune, container stats/inspect/update
21. **Backup router** (~4 missing): execute-backup, restore-backup, schedule-backup
22. **Provider routers** (~15 missing): bitbucket.rs, gitea.rs, gitlab.rs (5 endpoints each)
23. **Database routers** (~30 missing): dump, restore, change-version, connection-url for each of 6 DB types
24. **Settings router** (~8 missing): save-server, save-smtp, save-telegram, save-discord, save-general

### P3 — Admin SPA Feature Gaps

25. **Replace AccessLogs mock with real API** — Entirely hardcoded data, no backend endpoint.
26. **Connect 3 unused WebSocket endpoints** — docker-container-logs, docker-stats, drawer-logs.
27. **Wire SourceProviderForm** — Repository picker, branch picker, provider selector, upload functionality (all API methods exist but unused).
28. **Add build type selector** — ApplicationDetail shows badge only, no UI to change.
29. **Add Docker resource config** — CPU limits, memory limits, health checks, restart policies.
30. **Make WebServer settings editable** — Currently read-only with disabled inputs.
31. **Add cluster join/leave UI** — API methods exist but no buttons in UI.
32. **Add Zod validation to all forms** — Only Login uses Zod; 10+ forms use manual `if` guards.
33. **Add 2FA to sidebar navigation** — Route exists but no nav item.

### P4 — Feature Parity (Dokploy has, Oxploy doesn't)

34. **Remaining builders** — Railpack, Heroku Buildpacks, Paketo Buildpacks (return UnsupportedBuildType)
35. **Job scheduler** — Cron-based scheduling (scheduler.rs is a stub)
36. **Remote server deployment** — SSH-tunneled Docker client for remote servers
37. **Server setup automation** — SSH-based Docker/Traefik provisioning scripts
38. **Docker registry auth in builds** — registry_id not connected to Docker pull/push auth
39. **Preview deployments** — PR webhook → build → deploy → cleanup lifecycle
40. **Monitoring alert thresholds** — CPU/memory → notification dispatch
41. **Let's Encrypt / ACME automation** — Certificate types exist but no ACME client
42. **Access log parsing** — Replace mock with real Traefik log ingestion
43. **Environment/project duplication** — Clone environments and projects
44. **Backup restore** — Restore from S3 backup
45. **Traefik middleware per-app** — Per-app middleware/redirect/security config generation

### P5 — Polish / Enterprise / Cloud

46. **Stripe billing** — Cloud tier (cfg-gated)
47. **SSO (OIDC/SAML)** — Enterprise feature
48. **Audit logging** — Enterprise feature (entity exists, no middleware)
49. **Whitelabeling** — Enterprise feature
50. **Custom roles** — Beyond built-in Owner/Admin/Member
51. **Template browser UI** — One-click app marketplace
52. **GPU support** — NVIDIA passthrough, CUDA detection
53. **Watch paths** — Deploy triggering on file pattern match
54. **Distributed tracing** — OTLP/Jaeger/Zipkin integration
55. **CLI commands** — reset-password, reset-2fa, wait-for-db, openapi, doctor

---

## Crate-by-Crate Status

| Crate | Lines | Key Modules | Maturity |
|-------|-------|-------------|----------|
| `oxploy-cli` | ~170 | serve, migrate, setup-admin, config | **Good** |
| `oxploy-api` | ~6,500 | 47 routers (~260 handlers), 6 WebSocket endpoints, auth | **Done** |
| `oxploy-domain` | ~5,000 | 30+ enums, 30+ entities, RBAC, compose/*, env, swarm, traefik | **Done** |
| `oxploy-infra` | ~8,000 | Docker (694 lines/40+ fn), SSH (341 lines), Git (395 lines), S3 (~500 lines), DB services (4,468 lines/205 fn), 67 entities, 11 migrations | **Done** |
| `oxploy-jobs` | ~3,500 | deploy (1,126 lines), build (452 lines), backup, cleanup, scheduler (stub) | **Good** |
| `oxploy-auth` | ~3,500 | password, session, rbac, api_key, totp, encryption, banning, lockout, recovery, reset, impersonation, ws_auth, oauth (types only) | **Good** |
| `oxploy-providers` | ~2,000 | github, gitlab, gitea, bitbucket, registry, webhook | **Done** |
| `oxploy-traefik` | ~1,590 | writer (623), setup (475), labels (267), reader (135) | **Done** |
| `oxploy-monitoring` | ~1,200 | container_watcher, health, metrics, storage | **Done** |
| `oxploy-notifications` | ~1,500 | 7 channels + dispatcher | **Done** |
| `oxploy-templates` | ~1,500 | compose, dockerfile, nginx, traefik_config, helpers, processors | **Done** |
| `oxploy-test-support` | ~800 | containers, db, helpers, fixtures | **Good** |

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

`oxploy-auth::session::InMemorySessionStore` uses `Mutex<HashMap>`. No database-backed implementation exists anywhere in the codebase. All user sessions are invalidated on every server restart or redeploy.

**Fix:** Implement `DbSessionStore` using SeaORM against the `session` entity.

### 21.4 `updated_at` Returns `created_at` (4+ routers)

**Severity: MEDIUM** — Bug in list handlers.

```rust
// application.rs:51, compose.rs, postgres.rs, and others
let app = m.into_json_response();
// m.created_at is used for updated_at field
```

The response serialization maps `created_at` to both `created_at` and `updated_at` fields.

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

### 21.7 Traefik Path Inconsistency

**Severity: MEDIUM** — `deploy.rs` writes to `/etc/oxploy/traefik/` while `writer.rs` defaults to `/etc/dokploy/traefik/`. Traefik reads from one path, causing config mismatch.

### 21.8 Gitea Hardcoded URL

**Severity: LOW** — `deploy.rs:505` has `gitea.example.com` hardcoded for Gitea clone URLs instead of reading from the provider config.

### 21.9 Compose Deploy Shells Out to CLI

**Severity: LOW** — Compose deploy uses `tokio::process::Command("docker")` with `let _ =` discarding errors, instead of using the bollard Docker API client.

---

## 22. Deep Audit: Security Findings

| # | Issue | Severity | Location | Detail |
|---|-------|----------|----------|--------|
| 1 | Password reset returns URL | **HIGH** | `auth.rs` reset handler | Password reset endpoint returns the full reset URL in the response body. An attacker intercepting the response can use the token. |
| 2 | DB credentials in plaintext | **HIGH** | `postgres.rs`, `mysql.rs`, etc. | Database passwords are stored unencrypted in the `env` JSON column. CLAUDE.md specifies AES-256-GCM encryption at rest via `aes-gcm` crate, but it's not implemented. |
| 3 | SSH host key verification disabled | **HIGH** | `ssh::client` | `check_server_key` callback always returns `true`, making all SSH connections vulnerable to MITM attacks. |
| 4 | No secrets encryption at rest | **HIGH** | All entities with secrets | `OXPLOY_DATA_KEY` is defined in CLAUDE.md but no code uses `aes-gcm` for encrypting sensitive fields (DB passwords, API keys, SSH private keys, registry tokens). |
| 5 | No rate limiting on auth endpoints | **MEDIUM** | `auth.rs` | CLAUDE.md specifies `tower_governor` per (IP, username) on auth endpoints. No rate limiting middleware is applied. |
| 6 | Cookie not SameSite=Strict | **LOW** | Session config | Cookie is `SameSite=Lax` per spec, but for an admin panel `Strict` would be more appropriate. |

---

## 23. Deep Audit: Admin SPA Bugs & Gaps

### 23.1 Mock Data Pages (Line-by-line review of all 33 admin SPA pages + API client)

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

## 24. Deep Audit: Missing Backend Endpoints (~78)

### Priority Routers (most used features)

| Router | Dokploy Endpoints | Oxploy Endpoints | Missing |
|--------|-------------------|------------------|---------|
| `application.ts` | ~30 | 12 | save-github, save-gitlab, save-gitea, save-bitbucket, save-docker, save-build-type, save-docker-context, save-domains, reload, save-ports, save-mounts, save-env, save-secrets, save-security, save-redirects, save-health, save-resources, refresh-token, clean-logs, change-status, save-preview-settings |
| `compose.ts` | ~20 | 10 | save-github, save-gitlab, save-gitea, save-bitbucket, save-docker, save-compose-file, reload, save-env, refresh-token, clean-logs, change-status |
| `server.ts` | ~12 | 7 | setup (provision), update-server, install-docker, start-traefik, server-resources |
| `docker.ts` | ~15 | 7 | swarm deploy stack, image search, image tag, prune-all, container stats, container inspect, container update |
| `backup.ts` | ~8 | 4 | execute-backup, restore-backup, schedule-backup |
| `deployment.ts` | ~5 | 2 | cancel, retry, logs-stream |
| `notification.ts` | ~8 | 6 | test-all, toggle-enabled |
| `settings.ts` | ~10 | 2 | save-server, save-smtp, save-telegram, save-discord, save-general |
| **Total** | **~108** | **~50** | **~58** |

### Provider Routers (entirely missing)

| Router | Endpoints |
|--------|-----------|
| `bitbucket.ts` | ~5 (save-repo, webhook, branches, repos, refresh) |
| `gitea.ts` | ~5 (same pattern) |
| `gitlab.ts` | ~5 (same pattern) |
| **Total** | **~15** |

### Database Routers (each has ~5 missing)

Each of the 6 database routers is missing: dump-database, restore-database, change-version, change-status (beyond basic), connection-url, external-credentials.
**Total: ~30 missing** across all DB routers.

---

## 25. Deep Audit: Dokploy UI Features Missing in Oxploy

> **Source:** Comparing Dokploy page components vs Oxploy Svelte pages feature-by-feature.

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
| 2 | SSH host key verification disabled | HIGH | `check_server_key` always returns `true`. All SSH connections vulnerable to MITM. |
| 3 | 3/6 builders return `UnsupportedBuildType` | MEDIUM | Railpack, Heroku, Paketo are stubs. |
| 4 | No secrets encryption at rest | HIGH | `aes-gcm` crate listed in CLAUDE.md but never used. All secrets stored plaintext in DB. |
| 5 | Scheduler is empty stub | MEDIUM | 50-line file with no cron logic. |
| 6 | Backup execution not wired | MEDIUM | Backup job structure exists but dump→S3 pipeline untested. |
| 7 | Traefik middleware generation incomplete | MEDIUM | Per-app middleware/redirect/security config not generated. |
| 8 | No server provisioning | MEDIUM | No SSH-based Docker/Traefik installation scripts. |
| 9 | OAuth token exchange not implemented | LOW | `oauth.rs` has types only, no HTTP client for provider token exchange. |
| 10 | No ACME/Let's Encrypt client | LOW | Certificate types exist but no automated certificate provisioning. |

---

## Overall Assessment

**Oxploy is ~60-65% feature-complete vs Dokploy** for the core platform (revised down from initial 70-80% estimate after line-by-line deep audit).

### What works well
- API layer: 46 routers with real handler logic (~160 endpoints)
- Data layer: 67 entities, 11 migrations, 205 CRUD functions
- Infrastructure clients: Docker (694 lines), SSH (341 lines), Git (395 lines), S3 (~500 lines)
- Deploy pipeline: Full build → deploy → Traefik config flow (1,126 lines)
- WebSocket: All 6 endpoints have real backend implementations
- Auth modules: 16 modules with argon2id, RBAC definitions, 2FA, banning
- Admin SPA: 33 pages with real API integration and 60 E2E tests
- Notifications: All 7 channels make real HTTP/SMTP calls

### Critical gaps discovered by deep audit
- **Fake pagination** — All list endpoints load ALL records, then slice in-memory (scalability blocker)
- **Zero RBAC enforcement** — Auth extracted but never checked (security blocker)
- **In-memory sessions** — Lost on every restart (reliability blocker)
- **No secrets encryption** — DB passwords, API keys, SSH keys stored in plaintext (security blocker)
- **~78 missing backend endpoints** across priority routers
- **3 WebSocket endpoints not connected** from admin SPA
- **AccessLogs page entirely mock** data
- **Multiple property name bugs** (camelCase vs snake_case)
- **Environment vars never loaded** in ApplicationDetail

### Estimated effort to reach parity
- **Critical fixes** (pagination, RBAC, sessions, encryption): 2-3 weeks
- **Missing backend endpoints** (~78): 3-4 weeks
- **Admin SPA bug fixes & gaps**: 1-2 weeks
- **Remaining builders** (3 stubs): 1 week
- **Job scheduler** (cron): 1 week
- **Remote server deployment** (SSH Docker): 2 weeks
- **Enterprise features** (SSO, audit, etc.): gated behind `cfg(feature = "cloud")`

**Total estimated: 10-14 weeks to full Dokploy feature parity.**
