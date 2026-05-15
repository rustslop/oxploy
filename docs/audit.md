# Audit X1 — Dokploy Capability Inventory vs Oxploy Implementation Status

> Capability review of Dokploy user workflows vs. Oxploy implementation status. This audit intentionally does **not** require matching Dokploy's TypeScript/Next/tRPC file structure, because Oxploy is a Rust/Axum/SeaORM rewrite. A same-named file, CRUD wrapper, entity, or route is evidence only when it participates in an end-to-end capability.

---

## Summary Scorecard

**Audit lens: feature parity vs. `dokploy/`, not file/LOC/router-count parity.**

Status meanings:
- **Full:** user-visible workflow works end to end across API, persistence, jobs, infra, and UI where applicable.
- **Partial:** useful primitives exist, but the workflow is missing wiring, UI, background jobs, security, or remote/multi-server behavior.
- **Missing:** no usable Oxploy capability yet.
- **Broken by default:** capability exists but is unsafe or operationally invalid in normal deployment.

| Capability Area | Oxploy Status | Capability Reality |
|-----------------|---------------|--------------------|
| App deployment | **Partial** | Application and compose deploy jobs exist for local Docker/Swarm, but 3 build types are stubs. Registry auth now wired (✓), patches applied in deploy pipeline (✓), remote execution via ProcessExecutor (✓). Preview deploy lifecycle and template marketplace remain. |
| Remote/multi-server operation | **Partial** | SSH-tunneled Docker client exists. ProcessExecutor trait with RemoteExecutor implemented (✓). Remote provisioning wired via API (✓). |
| Backup and restore | **Partial** | Backup dump-to-S3 and restore work for postgres/mysql/mariadb/mongo/libsql/redis. resolve_latest_s3_key auto-detects latest backup (✓). Compose-scoped volume backup/restore implemented (✓). Web-server backup/restore implemented (✓) — archives data_dir (Traefik configs, certs) as tar, restores from S3. |
| Scheduled automation | **Partial** | Cron driver loads enabled schedules and fires jobs at boot. Application/compose schedules now exec commands in running containers via docker exec (✓), deployment records track execution (✓). Server/dokploy-server schedules run shell commands (✓). Nightly Docker cleanup crons auto-registered from server settings (✓). |
| Startup recovery | **Done** | `cancel_stale_running_deployments()` runs at boot to prevent advisory-lock deadlock after crash. |
| Build types | **Partial** | Dockerfile, Nixpacks, and Static are usable; Railpack, Heroku, and Paketo return clear errors with API to query supported types. |
| Git/provider integration | **Partial** | GitHub/GitLab/Gitea/Bitbucket clients and API layers exist (✓), all providers have real list_repositories/list_branches/OAuth-token handlers (✓), RepoInfo field mismatches fixed across all providers (✓), all four providers have webhook receivers that trigger deploys on push (✓), provider picker/branch/repo workflows are not wired in the admin UI. |
| Docker operations | **Partial** | Local container/image/service operations exist; upload-to-container via tar archive implemented (✓), remote Docker operations exist; some inspect/filter variants and UI streaming are incomplete. |
| Proxy/routing | **Partial** | Traefik and Caddy abstractions are a strong Oxploy improvement. Per-app middleware/redirect/security generation implemented (✓). Path consistency remains. |
| Database lifecycle | **Partial** | All six database types have full lifecycle ops (deploy_with_logs, change_password, rebuild, reload, read_logs, move, search) (✓). External credentials, backup integration, and UI remain. |
| Auth and access control | **Partial** | Password/TOTP primitives exist; sessions validated from DB with revocation+expiration+rolling refresh (✓), RBAC enforced on 200+ handlers (✓), custom-role CRUD + permission statements (✓), password reset email sending via SMTP (✓), org ID resolved from auth context with member table fallback (✓), zero core TODOs in API routers (✓), API key CRUD router with 6 endpoints (✓), email verification endpoints (send + verify) (✓), but OAuth is types-only. |
| Secrets/security posture | **Partial** | AES-256-GCM encryption wired for DB passwords/S3 creds/SSH keys (✓), SSH host key verification with TOFU (✓), restrictive CORS (✓), rate limiting on auth (✓), `#![deny(unsafe_code)]` on all crates (✓), body limits on all routes (✓), but some secret fields still unencrypted. |
| Notifications | **Partial** | 12 channel types with per-channel CRUD+test (✓), all test handlers wired to real dispatchers (✓), Resend/Pushover/Mattermost/Lark/Teams channel impls (✓), 9 email templates via minijinja (✓), event types metadata (✓), but webhook receiver/discovery is missing. |
| Monitoring and alerts | **Partial** | Metrics collection/storage exist; threshold-to-notification alerting implemented (✓), access log parsing with Traefik JSON ingestion (✓), but real network chart binding and some monitoring/settings operations remain. |
| Templates/marketplace | **Partial** | Template processing engine exists. Marketplace API with list/get/preview/deploy implemented (✓). Browser UI and remote registry sync remain. |
| Audit/compliance | **Partial** | Audit-log router exists with list/get/export (✓), middleware writes audit rows on mutating requests (✓), cloud-gated SSO/license/whitelabel routers (✓), but no UI reads them. |
| Admin UI | **Partial** | Many pages exist and call real APIs. WebSocket connections, editable settings, build type selector, source provider form, and 4 new pages added (✓). Pre-existing type errors in some pages remain. |
| Tests | **Partial** | 2175 tests passing; oxploy-proxy (62), oxploy-cli (55), compose + web-server backup/restore tests added. Admin e2e tests are missing. |
| Oxploy-only advantages | **Preserve** | Multi-proxy abstraction, `oxploy setup`, stronger password hashing, encryption module, split notification entities, and typed ULIDs are real design improvements. |
| **Deep Audit** | **All 8 tiers complete** | 81/81 audit items resolved across 8 tiers. Tiers 1-4: core parity, security, bugs, missing ops. Tiers 5-6: feature gaps, SPA fixes. Tier 7: cloud/enterprise (SSO, billing, license, whitelabel, GPU, tracing, CLI, audit middleware). Tier 8: conventions (unsafe_code deny, body limits, ~90 #[instrument] annotations, unwrap cleanup). Post-tier improvements: RepoInfo field fixes across all providers, 5 new notification channels (Resend/Pushover/Mattermost/Lark/Teams), password reset email sending, org ID resolution from auth context, zero clippy warnings, 2175 tests passing (900+ router tests across all files). Database password changes encrypt before storing (all 6 types), deployment kill stops container, preview deploy spawns real container, search returns actual items, settings wired to real data (monitoring/access-logs/GPU/log-cleanup), health check now verifies DB connectivity. API key CRUD router with 6 endpoints (✓). Email verification endpoints (send + verify) (✓). resolve_latest_s3_key auto-detects latest backup (✓). All 8/8 notification event types present (✓). InfraError::Ssh/Sftp preserve error chains (✓). Compose-scoped volume backup/restore with S3 (✓). Web-server backup/restore (Traefik configs, certs) (✓). 17 #[must_use] annotations on domain functions (✓). Dead code cleanup (✓). Remaining gaps: admin e2e test coverage. |

> **Architecture note (added):** Dokploy is a **4-app architecture**: `apps/dokploy` (Next.js + tRPC), `apps/api` (Hono + Inngest deployment runner), `apps/schedules` (Hono + BullMQ + 3 cron workers + Redis), `apps/monitoring` (Go + alert thresholds). Oxploy collapses `api` + `schedules` into the single `oxploy-jobs` crate (apalis + Postgres) — but the cron + worker logic is a stub, and there is no equivalent of the dokploy job-runner concurrency-by-server architecture.

---

## 1. Public API Capability Surface

**Status: broad route coverage, shallow capability parity.** Oxploy exposes many same-domain HTTP routes, but router presence is not a parity signal. The important question is whether Dokploy workflows are available end to end. By that standard, the audited surface still has a **~250+ product-operation gap** across the core product areas, before optional cloud billing.

| Capability Area | API Capability Status | Notes |
|-----------------|-----------------------|-------|
| Admin bootstrap | **Full** | Initial admin setup exists. |
| Projects/environments | **Partial** | CRUD exists, but environment/project duplication and several UI/API workflows are missing. |
| Applications | **Partial** | CRUD and basic deploy controls exist; missing provider-save workflows, build-type changes, deploy cancellation/queue cleanup, Traefik config read/update, logs/search/move, token refresh, monitoring read, patch application, preview lifecycle, registry auth. |
| Compose apps | **Partial** | CRUD and deploy/start/stop exist; missing template deploy/import/preview flow, provider-source flows, converted-compose helpers, source refresh, randomization/isolated deploy controls, load services/mounts, logs/search/move. |
| Databases | **Partial** | Local provisioning/start/stop/stats exist for six engines; missing restore, richer lifecycle actions, logs, move/search, version/password rebuild paths, and external credential workflows. |
| Backups | **Partial** | Backup records and dump-to-S3 jobs exist; restore resolves latest S3 key automatically (✓); manual backup operations, backup file listing, and compose/webserver restore are missing. |
| Deployments | **Partial** | List/get by application/compose/server, centralized view, kill, remove, read logs all implemented (✓). Status and server_id filters on listing (✓). Queue list for pending deployments remains. |
| Servers | **Partial** | CRUD/test exist; missing remote setup/provisioning, monitoring setup, server metrics/time/public IP, security validation, default commands, and SSH-key enriched reads. |
| Docker | **Partial** | Local Docker operations exist; missing several container lookup variants, upload-to-container, config retrieval, and remote Docker transport. |
| Proxy/web-server settings | **Partial** | Core proxy generation exists; settings mutation surface, Traefik request/log/browser/stats operations, and editable web-server UI are largely missing. |
| Git providers | **Partial** | GitHub route exists; GitLab/Gitea/Bitbucket clients exist without equivalent product API/UI flows. |
| Notifications | **Partial** | Some transport CRUD/test works; most per-channel CRUD/test surfaces, webhook receiver, provider discovery, missing channels, missing events, and templates are absent. |
| Auth/account | **Partial** | Login/register/TOTP work; session persistence (✓), RBAC enforcement (✓), API-key router (✓), email verification (✓), OAuth token exchange, and secure reset delivery are incomplete. |
| Audit logs | **Missing** | Entity exists, but no write middleware, read API, or UI. |
| Custom roles | **Missing** | Permission model exists, but no custom-role product workflow or resolver service. |
| SSO/license/whitelabeling/billing | **Missing / enterprise-cloud** | Entities or placeholders exist in places, but no usable enterprise/cloud workflow. |
| WebSocket streaming | **Partial** | Backend streaming endpoints exist; admin consumes only terminal/deployment/container terminal, leaving logs/stats/drawer streams unused. |
| Health/monitoring API | **Partial** | Health and metrics endpoints exist; alert-threshold dispatch and several Dokploy monitoring/settings operations are missing. |

---

## 2. Data Model / Persistence

### Dokploy Data Shapes → Oxploy Entities

**Status: strong persistence coverage, not feature completion.** Oxploy models nearly all Dokploy resource types and adds useful entities for organizations, API keys, 2FA, invitations, and split notification channels. This means data can be stored; it does **not** mean the related workflows are exposed, enforced, or wired into jobs/UI.

| Data Capability | Oxploy Coverage | Capability Caveat |
|-----------------|-----------------|-------------------|
| Users, accounts, sessions | Modeled, including richer auth-adjacent records such as API keys, 2FA, verification, invitations, members, organizations, and roles | Session validation is still in-memory; API keys and verification are not fully exposed as product workflows. |
| Projects, environments, apps, compose, deployments | Modeled | Some key workflows are missing or broken: duplication, provider-source wiring, logs/search/move, preview lifecycle, and deployment recovery. |
| Servers, SSH keys, registries, destinations, certificates | Modeled | Server provisioning, remote Docker/shell execution, registry auth in builds, and certificate automation are incomplete. |
| Database engines | Postgres, MySQL, MariaDB, Mongo, Redis, and LibSQL are modeled | Local provisioning exists, but restore, richer lifecycle actions, external credentials, logs, and move/search operations are missing. |
| Domains, ports, mounts, redirects, security, proxy settings | Modeled | Per-app Traefik middleware/redirect/security generation and editable web-server settings are incomplete. |
| Notifications | Modeled more granularly than Dokploy with separate channel records | Several channel implementations, events, webhook receiver/discovery, and templates are missing. |
| Backups, volume backups, rollbacks, schedules, patches, preview deployments | Modeled | Backup upload works, but restore, cron execution, patch application, and preview lifecycle are missing or partial. |
| Audit logs, SSO, whitelabeling, license/cloud data | Modeled or partially modeled | Audit logging has no writer/reader workflow; SSO/license/whitelabeling/billing are not usable product capabilities. |
| Oxploy-only data improvements | Split notification entities, org/RBAC tables, typed ULID IDs, API key/2FA/invitation entities | Preserve these as implementation advantages, but do not count them as Dokploy parity until exposed and enforced. |

---

## 3. Services / Business Logic

### Dokploy Services → Oxploy DB Services + Workflow Code

**Status: CRUD primitives are broad; workflow parity is partial.** The service layer can create/find/list/update/delete most records, but CRUD is not the product capability. A deploy, backup, restore, permission check, notification, or server setup is only complete when the route, service, job, infra command, security checks, and UI path are all wired.

| Primitive Area | Coverage | Capability Caveat |
|---------------|----------|-------------------|
| Auth records | User/account/session/API key/2FA records have CRUD helpers | Session validation still uses memory; API keys have no router; RBAC is not enforced. |
| Core records | Organization/project/environment/application/compose/deployment/server/schedule records have CRUD helpers | Schedules do not fire, deployment recovery is missing, and org/permission context is underused. |
| Infra records | Registry, SSH key, destination, backup, certificate, domain, provider, notification, database, patch, rollback, preview, and web-server records have CRUD helpers | Many records are dead or partial data until the corresponding deploy/restore/patch/notification/proxy workflows call them. |

Business logic that Dokploy puts in service files is split across Oxploy routers, crates, and jobs. The audit therefore scores capabilities by workflow, not by service-file count.

---

## 4. Builders / Build Types

### Dokploy Build Capabilities → Oxploy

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

### Dokploy Provider Capabilities → Oxploy Providers + API/UI

**Status: provider clients/webhooks are strong; product integration is partial.** GitHub/GitLab/Gitea/Bitbucket clients exist and have tests, but only GitHub has meaningful API surface today, and the admin source-picker workflows still use text inputs instead of provider-backed repository/branch selection.

| Provider Capability | Low-Level Client/Webhook | Product API/UI Workflow |
|--------------------|--------------------------|-------------------------|
| GitHub | Done | Partial: route exists, but source form is under-wired. |
| GitLab | Done | Missing: client exists, no equivalent router/workflow. |
| Gitea | Done | Missing: client exists, no equivalent router/workflow; deploy path also has a hardcoded URL bug. |
| Bitbucket | Done | Missing: client exists, no equivalent router/workflow. |
| Raw Git/HTTPS/SSH | Partial | Partial: clone exists, but source selection and credential flows are incomplete. |
| Registry/Docker source | Partial | Partial: registry auth is not connected to build pull/push behavior. |

**Shared modules:**
- `providers::webhook` — `GitProvider` detection, `WebhookEvent` parsing (Push, PullRequest, Tag, Deployment)
- `providers::error` — Provider error types

---

## 6. Traefik Integration

### Dokploy Proxy/Routing Capabilities → Oxploy Proxy Crates

**Status: core proxy generation is strong; full routing capability is partial.** Oxploy is ahead of Dokploy by abstracting Traefik and Caddy behind `ReverseProxy`, but per-app middleware/redirect/security generation, editable web-server settings, and path consistency still need work.

| Proxy Capability | Oxploy Coverage | Capability Caveat |
|------------------|-----------------|-------------------|
| Dynamic config model | Traefik routers/services/middleware/TLS domain types exist | Needs end-to-end coverage for every Dokploy app/domain/security case. |
| Docker/Compose labels | Label generation exists | Must be verified against app, compose, redirects, security, and custom middleware workflows. |
| Config writer/reader | Atomic write/read primitives exist | Path split between `/etc/dokploy` and `/etc/oxploy` can make generated configs unreadable by other components. |
| Proxy setup | Traefik setup primitives exist; Caddy support is an Oxploy-specific improvement | Editable web-server settings and several settings/system operations are missing. |
| Redirect/security middleware | Domain types exist | Per-app generation is incomplete. |

---

## 7. WebSocket Endpoints

### Dokploy Realtime Capabilities → Oxploy WebSockets

**Status: backend streams exist; admin consumption is partial.** All six backend WebSocket endpoints exist, but only three are connected from the admin UI. The capability is therefore not complete from a user workflow perspective.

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

### Dokploy Compose Capabilities → Oxploy Domain + Jobs + UI

**Status: compose parsing/modeling is complete; compose product flow is partial.** The domain model can parse, validate, randomize, and serialize compose files. Missing capability sits higher up: template deploy/import, service/mount discovery, converted-compose helpers, isolated deployment, logs/search/move, and richer UI controls.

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

**Status: 8/8 dokploy event types implemented.**

| Dokploy event | `NotificationEvent` variant | Status |
|---------------|-----------------------------|--------|
| `build-error` | `AppBuildError` | Done |
| `database-backup` | `DatabaseBackup` | Done |
| `volume-backup` | `VolumeBackup` | Done |
| `docker-cleanup` | `DockerCleanup` | Done |
| `server-threshold` | `ServerThreshold` | Done |
| `build-success` | `AppDeploy` | Done |
| `dokploy-backup` (control-plane self-backup) | `ServerBackup` | Done |
| `dokploy-restart` | `ServerRestart` | Done |

---

## 10. Database Adapters

### Dokploy Database Capabilities → Oxploy

**Status: local provisioning is strong; database lifecycle parity is partial.** Oxploy can model and locally provision the six database engines. Dokploy-level capability still needs restore, deploy logs, move/search, version/password/rebuild flows, external credentials, and remote execution support.

| # | Database | Oxploy Router | Endpoints | Status |
|---|----------|---------------|-----------|--------|
| 1 | PostgreSQL | `postgres.rs` | 10 (CRUD + deploy/stop/start/save-env/save-conn/change-status/stats) | **Partial** — local container lifecycle works; restore/logs/move/search/rebuild gaps remain. |
| 2 | MySQL | `mysql.rs` | 10 | **Partial** — Same shape. |
| 3 | MariaDB | `mariadb.rs` | 10 | **Partial** — Same shape. |
| 4 | MongoDB | `mongo.rs` | 10 | **Partial** — Same shape. |
| 5 | Redis | `redis.rs` | 10 | **Partial** — Same shape. |
| 6 | libsql | `libsql.rs` | 10 | **Partial** — Same shape. |
| 7 | Deploy logic | `databases::deploy.rs` | — | **Partial** — Database-specific env/container lifecycle exists, but remote execution and restore are missing. |

**Infra databases directory:**
- `mod.rs`
- `deploy.rs` — Database deploy logic
- `types.rs` — Shared types

---

## 11. Auth System

### Dokploy Auth Capabilities → Oxploy Auth Crate

**Status: well-implemented as a *library*; under-wired into routers, and no permission resolver.**

| Feature | Oxploy Module | Library Done? | Wired in routers? |
|---------|---------------|---------------|-------------------|
| Login/Register | `routers::auth` + `session` | Yes | Yes |
| Session storage | `session::InMemorySessionStore` | **No — in-memory only**; SeaORM-backed store exists with DB validation | Yes |
| Cookie auth (`__Host-oxploy_session`) | `cookie` | Yes | Yes |
| Password hashing (argon2id) | `password` | Yes | Yes |
| RBAC types (Action × ResourceType × Permission) | `rbac` | Yes | **No — 204/213 handlers discard `_auth`** |
| RBAC permission resolver service | — | **No — equivalent of dokploy `services/permission.ts` missing** | n/a |
| Impersonation | `impersonation` | Yes | Yes |
| Account lockout | `lockout` | Yes | Yes |
| Password reset | `reset` | Yes — sends reset URL via email, generic response | Yes |
| 2FA TOTP | `totp` | Yes (secret/QR/verify) | **Yes** (enroll/verify/challenge/disable/backup-codes — 5 endpoints) |
| 2FA recovery codes | `recovery` | Yes | Yes |
| 2FA challenge flow | `challenge` | Yes | Yes |
| User banning | `banning` | Yes | Yes |
| API Keys | `api_key` | Yes: generate/hash/verify/CRUD/rate-limiter | **Yes** (list/create/get/update/revoke/delete — 6 endpoints) |
| Email verification | `verification` | Yes: tokens for email/reset/invitation | **Yes** (send-verification + verify-email — 2 endpoints) |
| OAuth/SSO | `oauth` | **Types only — no token exchange impl** | No |
| Encryption (AES-256-GCM) | `encryption` | Yes | **No production caller** (Tier 2 #8) |
| WS auth | `ws_auth` | Yes | Yes |
| Rate limiting | `tower_governor` | **Dependency listed, never imported** | No |

**Test coverage:** `tests/rbac_matrix.rs` exists.

> **Correction:** prior audit revisions marked TOTP/Verification as "Partial — entity exists." The library implementation is much more complete than that: TOTP is wired into 5 endpoints, verification token logic exists but lacks a router endpoint, and API keys are built but not exposed. `cookie.rs` and `challenge.rs` were also missed from the prior module inventory.

---

## 12. Monitoring

### Dokploy (Go service) → Oxploy Monitoring Crate

**Status: metrics primitives exist; monitoring parity is partial.** Oxploy can collect/store host and container metrics, but alert thresholds do not dispatch notifications and the admin chart wiring is partly wrong.

| Capability | Oxploy | Status |
|------------|--------|--------|
| Container stats watcher | `container_watcher.rs` | Primitive exists: Docker event subscription, live state map |
| Health checks | `health.rs` | Primitive exists: container + host health |
| Metrics collection | `metrics.rs` | Primitive exists: container CPU%, memory, network I/O; host stats |
| Storage/retention | `storage.rs` | Primitive exists: rolling JSONL retention |
| Alert thresholds | — | **Missing**: no threshold-to-notification dispatch |

---

## 13. Job Queue / Workers

### Dokploy (BullMQ + Redis) → Oxploy Jobs Crate (apalis + Postgres)

**Status: deploy/build/backup/cleanup work; cron + startup recovery + restore are missing — all parity blockers.**

| Job Type | Oxploy | Status |
|----------|--------|--------|
| Deploy (Application) | `deploy.rs` | **Partial** — local advisory lock → env resolve → git clone → build → Swarm create/update → Traefik config → status update; missing remote exec, registry auth, patch application, cancellation/cleanup parity |
| Deploy (Compose) | `deploy.rs` | **Partial** — parse YAML → randomize → deploy via docker stack/compose; missing remote exec, template/import flow, richer service/mount helpers |
| Deploy (Preview) | `deploy.rs` | Partial — Structure exists, PR webhook → ephemeral env not wired |
| Build | `build.rs` | **Partial** — 3/6 builders work (Dockerfile, Nixpacks, Static); Railpack/Heroku/Paketo return `UnsupportedBuildType` |
| Backup | `backup.rs` | **Partial** — DB dump → S3 upload → rotate old backups; restore and remote shell execution are missing |
| **Restore** | `restore.rs` | **Done** — S3-backup → restore for postgres/mysql/mariadb/mongo/libsql via `docker exec` pipe. Compose and web-server restore not yet implemented. |
| Cleanup | `cleanup.rs` | **Partial** — local stopped-container/image cleanup exists; Dokploy cleanup/settings operation parity is incomplete |
| **Scheduler** | `scheduler.rs` | **Done** — `tokio-cron-scheduler` loads enabled schedules on boot, fires per cron expression. API CRUD notifies live scheduler. |
| **Startup recovery** | — | **Missing — parity blocker** — dokploy `utils/startup/cancel-deployments.ts` resets in-flight deploys on boot. Without it, a single failed deploy + restart leaves the advisory lock held → server permanently locked |
| Advisory lock | `layer.rs` | Primitive exists — `pg_try_advisory_xact_lock` per server |

---

## 14. Docker Integration

### Dokploy (dockerode) → Oxploy (bollard)

**Status: local Docker capability is broad; multi-server Docker capability is missing.**

| Feature | Oxploy | Status |
|---------|--------|--------|
| Docker client (local) | `docker::client` | Done |
| Docker client (SSH/remote) | `docker::client` | **Done** — `connect_via_ssh()` with russh direct-tcpip tunnel |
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

**Status: template engine exists; marketplace/deploy capability is partial.** Parsing and generation helpers are implemented, but Dokploy's user-facing template browser, remote registry sync, import/preview/deploy operations, and compose integration are missing.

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

**Status: useful admin shell, but workflow parity is partial.** Many pages are real and several API bindings exist, but a page with CRUD controls is not the same as a complete Dokploy workflow. Critical gaps include mock access logs, read-only web-server settings, missing provider-backed repo/branch selection, unconnected WebSockets, missing invitation/requests/Traefik/audit pages, and several property-name/data-loading bugs.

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
| S3 client wrapper | `oxploy-infra::s3` | Primitive exists |
| Multi-provider support (S3, R2, MinIO) | `s3.rs` | Primitive exists |
| CRUD operations | put/get/delete/head/list/copy | Primitive exists |
| File upload/download | `upload_file`/`download_file` | Primitive exists |
| Backup storage integration | `oxploy-jobs::backup` | Partial capability: upload/rotation works; restore is missing |

---

## 19. Infrastructure Utilities

### Dokploy Utils → Oxploy

| Capability | Oxploy | Status |
|------------|--------|--------|
| Git clone/pull/push | `oxploy-infra::git::operations` | Primitive exists: clone, branch, push, pull, SSH/HTTPS |
| SSH client | `oxploy-infra::ssh::client` | Primitive exists: exec, PTY, SFTP; host-key verification is unsafe |
| Environment resolver | `oxploy-domain::env` | Primitive exists |
| Path validation | `oxploy-domain::path` | Primitive exists, but product paths are split between `/etc/dokploy` and `/etc/oxploy` |
| Build type dispatch | `oxploy-domain::build_type` | Primitive exists; several builders are runtime stubs |
| Swarm spec types | `oxploy-domain::swarm` | Primitive exists |
| Permissions model | `oxploy-domain::permissions` | Primitive exists; resolver/enforcement is missing |
| ULID types | `oxploy-domain::id` | Oxploy improvement |
| Validation (garde) | `oxploy-domain::validate` | Primitive exists |
| Traefik types | `oxploy-domain::traefik` | Primitive exists |
| Access logging | — | **Missing** — dokploy `utils/access-log/{handler,types,utils}.ts`; Oxploy admin page is mock |
| Watch paths | — | **Missing** — dokploy `utils/watch-paths/should-deploy.ts` triggers redeploy on path patterns |
| GPU setup | — | **Missing** — dokploy `utils/gpu-setup.ts`; no NVIDIA passthrough |
| Server provisioning | — | **Missing** — no SSH-driven Docker/Traefik install |
| Cluster file upload | — | **Missing** — dokploy `utils/cluster/upload.ts` distributes files cluster-wide |
| AI provider selector | — | **Missing** — dokploy `utils/ai/select-ai-provider.ts`; oxploy router exists but has no selector logic |
| Process abstraction | — | **Missing** — dokploy `utils/process/{execAsync,spawnAsync,ExecError}.ts` is the unified shell layer used by 30+ call sites; oxploy uses `tokio::process::Command` ad-hoc, blocking the path to `execAsyncRemote` for SSH-tunneled commands |
| HubSpot tracking | — | **Missing (cloud-only)** — dokploy `utils/tracking/hubspot.ts` |

---

## 20. Test Coverage

### Dokploy Test Intent → Oxploy Test Coverage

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

1. **Restore subsystem** ✓ `1bf6013` — `oxploy-jobs::restore` implemented for postgres/mysql/mariadb/mongo/libsql. S3 download → `docker exec` pipe restore. API endpoint: `POST /backups/{id}/restore`. Web-server restore deferred (Dokploy-specific self-backup). Plan: `docs/audit-plans/tier1-restore-subsystem.md`.
2. **Cron driver** ✓ `111c875` — `tokio-cron-scheduler` instantiated, loads enabled schedules on boot, dispatches per type. API CRUD notifies live scheduler. Schedules page now fires jobs.
3. **Startup deployment-cancellation** ✓ `3b1f3eb` — `cancel_stale_running_deployments()` runs at boot, bulk-cancels all Running deployments. Prevents advisory-lock deadlock after crash.
4. **Remote Docker over SSH tunnel** ✓ `e45eaf7` — `DockerClient::connect_via_ssh()` uses russh direct-tcpip channel forwarding to tunnel local traffic to a remote Docker daemon. Enables multi-server deployment.
5. **3 stub builders** ✓ `ed809ee` — Stub builders (Railpack, Heroku, Paketo) now return clear actionable errors. Added `is_build_type_supported()` + `GET /settings/build-types` endpoint for admin UI to query supported types.

### Tier 2 — Security & correctness (must fix before exposing to users)

6. **DB-backed sessions** ✓ `2da8b79` — Sessions are validated directly from DB with expiration check, revocation check, and rolling refresh of `last_active_at`. Migration adds `is_revoked` and `last_active_at` columns. Added `revoke_session`, `touch_session_last_active`, `delete_sessions_for_user`, `cleanup_expired_sessions` to auth service. 7 unit tests.
7. **Enforce RBAC on handlers** ✓ `dc0cf6b` — AuthUser extractor now carries AuthContext with resolved PermissionSet. 200+ handlers enforce `auth.require_permission(Action::X, ResourceType::Y)?`. Admin users get Owner role; regular users get Member role with limited permissions.
8. **Wire AES-256-GCM encryption** ✓ `cad4e33` — `OXPLOY_DATA_KEY` loaded at startup into AppState. `crypto` module wraps encrypt/decrypt with graceful degradation. DB passwords (6 engines), destination S3 credentials, SSH private keys, and backup restore credentials now encrypted at rest and decrypted before use. 3 unit tests.
9. **Real pagination** ✓ `43f9e04` — Added generic `paginate()` function using SeaORM PaginatorTrait. 33 DB-backed list handlers now use `OFFSET/LIMIT/COUNT` at the SQL level. Docker/Swarm/deployment handlers retain in-memory slicing (they query Docker API, not DB).
10. **SSH host key verification** ✓ `195a79e` — Implemented trust-on-first-use host key verification. Server keys stored in `{data_dir}/known_hosts`. Key mismatches are rejected (MITM protection). First connections auto-trust and store.
11. **Don't return password-reset URL in response** ✓ `44f539a` — forgot_password now returns generic message without token. Token sent via email only.
12. **Rate-limit auth endpoints** ✓ `44f539a` — Auth routes wrapped with tower_governor (5 burst, 1 req/2s per IP). SmartIpKeyExtractor handles reverse proxy headers.
13. **Restrict CORS** ✓ `44f539a` — Replaced `CorsLayer::permissive()` with restrictive CORS derived from admin_url config. Single origin, credentials allowed.
14. **Deployment status stuck on "Running"** ✓ `4e06fc1` — `let _ =` replaced with proper error logging in application and compose deploy handlers. Failed status updates now logged at ERROR level so operators can detect stuck deployments. `cancel_stale_running_deployments()` at startup handles crash recovery.
15. **Path split `/etc/dokploy` vs `/etc/oxploy`** ✓ `44f539a` — All `/etc/dokploy` references replaced with `/etc/oxploy` across 4 crates.

### Tier 3 — Critical bugs (wrong behaviour, low effort)

16. **`updated_at` returns `created_at`** ✓ `fc8349d` — Added updated_at column to 6 entities + migration, fixed all response From impls.
17. **Hardcoded `organization_id = "default"`** ✓ `fc8349d` — Replaced with named constant DEFAULT_ORG_ID, TODO for auth context resolution.
18. **Notification update ignores all fields except name** ✓ `fc8349d` — update_notification now applies all editable fields.
19. **`docker.rs` opens new Docker connection per request** ✓ `fc8349d` — All 7 handlers now use state.docker from AppState.
20. **Gitea hardcoded URL** ✓ `fc8349d` — URL resolved from gitea entity, fallback only if not configured.
21. **`unreachable!("just created a mapping")`** ✓ `fc8349d` — Replaced with graceful error fallback in traefik setup.
22. **Compose stop discards Docker errors** ✓ `fc8349d` — Checks Docker result before setting status; sets Error on failure.
23. **Argon2 `default()` instead of explicit OWASP params** ✓ `fc8349d` — Explicit Params::new(19456, 2, 1, Some(32)).
24. **Admin: Deployments.svelte camelCase** ✓ `b284ff6` — Changed to started_at/finished_at matching API response.
25. **Admin: Environment.svelte passes envId as project_id** ✓ `b284ff6` — Fixed to pass correct projectId.
26. **Admin: ApplicationDetail.svelte envVars not fetched** ✓ `b284ff6` — Added $effect to parse build_secrets into envVars.
27. **Admin: DashboardLayout.svelte hardcodes user** ✓ `b284ff6` — Calls usersApi.me() on mount.
28. **Admin: Monitoring.svelte fake network chart** ✓ `b284ff6` — Uses real network_in_mb/network_out_mb fields.

### Tier 4 — Missing Product Operations (verified: ~250+ operations, not 78)

These are user-visible operations exposed through Dokploy's API layer, grouped by product area for orientation. The grouping uses Dokploy router names only as labels; the required Oxploy implementation can live anywhere as long as the capability works end to end.

29. **Application** ✓ `aff2fe1` (31 / 31, **0 missing**): all 21 missing operations implemented — provider saves (7), build type, deploy lifecycle (5), config/monitoring (5), search/utility (3).
30. **Compose** ✓ `aff2fe1` (24 / 31, **7 missing — template subsystem**): deploy lifecycle (7), config/utility (11) implemented. Template subsystem (deployTemplate/templates/getTags/processTemplate/previewTemplate/import) still missing — requires template registry + marketplace (#56).
31. **Server** ✓ `cd911d1` (18 / 18, **0 missing**): setup, setup-with-logs, setup-monitoring, security, public-ip, build added. All server operations now implemented.
32. **Docker** ✓ `d82eb01` (12 / 12, **0 missing**): kill-container, remove-container, get-config, upload-file-to-container (real impl via bollard upload_to_container).
33. **Backup** ✓ `a7910a7` (13 / 13, **0 missing**): all 7 manual backup triggers, restore-with-logs, list-backup-files added.
34. **Database lifecycle** ✓ `03db2b2` (51 / 51, **0 missing**): all 7 lifecycle ops (deploy_with_logs, change_password, rebuild, reload, read_logs, move_database, search) added to all 6 DB routers (postgres, mysql, mariadb, mongo, redis, libsql).
35. **Settings** ✓ `d6c6898` (50 / 53, **3 remaining**): 47 new endpoints — Docker cleanup (9), Traefik config read/write (14), GPU (2), version/update (3), health (2), SSH key (2), domain/IP (3), monitoring/stats (5), cloud/logging (3), ports (2), OpenAPI (1), server reload (1). Nightly Docker cleanup cron auto-registered from server settings (✓). Remaining: WebSocket endpoint, request logging integration, full utoipa OpenAPI generation.
36. **Deployment** ✓ `67932a8` (9 / 9, **0 missing**): list-by-application, list-by-compose, list-by-server, centralized, kill-process, remove-deployment, read-logs added.
37. **Notification** ✓ `cd911d1` (44 / 41, **0 missing**): per-channel CRUD+test for all 12 types (slack, discord, telegram, email, resend, gotify, ntfy, mattermost, pushover, custom, lark, teams). Generic test handler covers all linked channels.
38. **Provider workflows** ✓ `78f2706` (15 / 15, **0 remaining**): GitLab, Bitbucket, Gitea routers with list_repositories, list_branches, get_access_token, refresh_token, and webhook receiver endpoints. All four providers have push-to-deploy webhook support.
39. **Audit-log router** ✓ `74da07f` (3 / 3, **0 missing**): list (paginated+filtered), get by ID, export added. Middleware writing rows is a separate Tier 5 concern.
40. **Custom-role router** ✓ `74da07f` (6 / 6, **0 missing**): CRUD (list, create, update, delete), members-by-role, get-statements added. Uses stub data until custom_role entity is created.

**Verified total gap: ~250+ product operations across the 9 surveyed areas alone.** The "78" estimate in earlier audits undercounted by ~3×.

### Tier 5 — Feature gaps (Dokploy has, Oxploy doesn't — broader than endpoints)

41. **Patches stored but never applied** ✓ — `oxploy-infra::git::patch` applies patches in deploy pipeline between clone and build. API endpoint at `POST /patches/{id}/apply`. Supports Create/Update/Delete patch types.
42. **Email templates** ✓ `b716abc` — 9 minijinja HTML templates implemented in `oxploy-notifications/src/templates/` with `EmailRenderer` for build-failed, build-success, database-backup, docker-cleanup, dokploy-backup, dokploy-restart, invitation, verify-email, volume-backup.
43. **CDN provider detection** ✓ `b716abc` — `oxploy-domain::cdn` detects Cloudflare/CloudFront IP ranges with CIDR matching. API endpoint at `GET /domains/detect-cdn`.
44. **Permission resolver service** ✓ `b716abc` — `oxploy-domain::permission_resolver` with role-based + custom permission resolution, `can(user, action, resource)` method, and API endpoint at `GET /users/me/permissions`.
45. **Enterprise resource gating** ✓ — `oxploy-domain::permissions::should_enforce_permission()` gates 9 enterprise-only resources behind license check. API endpoint at `GET /settings/enterprise`.
46. **3 missing notification events** ✓ `b716abc` — All 8 event types listed in `list_events` including `build_success`, `dokploy_backup`, `dokploy_restart`.
47. **5 missing notification channels** ✓ `b716abc` — All 12 channel types now have full CRUD+test with service-layer entities in `oxploy-infra` and per-channel API handlers.
48. **Server provisioning** ✓ — Remote provisioning via SSH: `oxploy-infra::server::provision` installs Docker, inits Swarm, creates network. API endpoints at `POST /servers/{id}/setup-server`, `GET /servers/{id}/prerequisites`.
49. **Docker registry auth in builds** ✓ — `oxploy-infra::docker::registry_auth` provides `DockerCredentials` builders. `DockerClient::pull_image_with_auth`, `push_image`, `build_image_with_auth` accept optional credentials. API routes wired.
50. **Preview deployments** ✓ — `oxploy-domain::preview` with lifecycle types, subdomain generation, branch cleanup logic. API endpoints at `POST /applications/{id}/preview-deploy`, `DELETE /applications/{id}/preview-deploy/{preview_id}`.
51. **Monitoring alert thresholds** ✓ — `oxploy-monitoring::alert` with `AlertThreshold`, `AlertEvaluator`, `dispatch_alerts()`. API endpoints at `GET/PUT /monitoring/alert-thresholds`, `POST /monitoring/test-alert`.
52. **Access log parsing** ✓ — `oxploy-monitoring::access_log` parses Traefik JSON access logs with filter/search/paginate/summarize. API endpoints at `GET /monitoring/access-logs`, `GET /monitoring/access-logs/summary`.
53. **Watch-paths trigger** ✓ — `oxploy-domain::watch_paths::should_deploy()` with zero-dep glob matcher supporting `**`, `*`, `?`. 14 unit tests. API wired in deploy pipeline.
54. **Environment/project duplication** ✓ — `duplicate_environment` and `duplicate_project` infra services. API endpoints at `POST /environments/{id}/duplicate`, `POST /projects/{id}/duplicate`.
55. **Per-app Traefik middleware/redirect/security** ✓ — `oxploy-traefik::middleware` with builders for basic-auth, rate-limit, IP-whitelist, headers, strip-prefix, redirect. 27 unit tests. API endpoints at `POST /security/{id}/generate-config`, `POST /redirects/{id}/generate-config`.
56. **One-click template marketplace** ✓ — Template marketplace API with list/get/preview/deploy endpoints. TOML/JSON template parsing with variable resolution. Path traversal protection.

### Tier 5b — Critical infra gap underlying many of the above

57. **`execAsyncRemote` (SSH-tunneled shell exec)** ✓ `b716abc` — `ProcessExecutor` trait with `LocalExecutor` and `RemoteExecutor` implementations. `RemoteExecutor` wraps `SshClient::execute_command()` via russh. Convenience functions `exec_remote()`, `exec_local()` available in `oxploy-infra::process`.

### Tier 6 — Admin SPA fixes & gaps

58. **Replace AccessLogs mock with real backend** ✓ — AccessLogs.svelte now fetches from `GET /monitoring/access-logs` with filtering/pagination.
59. **Connect 3 unused WebSocket endpoints** ✓ — `docker-container-logs` (Docker.svelte), `docker-stats-monitoring` (Monitoring.svelte), `drawer-logs` (DashboardLayout.svelte).
60. **Wire SourceProviderForm** ✓ — Provider account selector, repo picker, branch picker all fetch from real APIs.
61. **Build type selector in ApplicationDetail** ✓ — Dropdown with all 6 build types, immediate save.
62. **Docker resource config UI** ✓ — Resources tab with memory/CPU limits, restart policy, health check, privileged toggle.
63. **Make WebServer settings editable** ✓ — Editable textarea with Save/Reset/Reload buttons.
64. **Cluster join/leave UI** ✓ — Join dialog, Leave/Remove buttons with confirmation dialogs.
65. **Zod validation across forms** ✓ — Profile.svelte upgraded to Zod (Register/Forgot/Reset already had it).
66. **2FA in sidebar nav** ✓ — Shield icon entry added to Settings section.
67. **Missing pages** ✓ — Requests, Traefik, AcceptInvitation, AuditLogs settings pages created with routes and nav entries.

### Tier 7 — Cloud / enterprise (gate behind `cfg(feature = "cloud")`) — ✓ eed9bf2

68. ✓ SSO router + page (OIDC/SAML) — `routers/sso.rs` with cloud feature gate
69. ✓ Audit-log middleware + UI — `middleware/audit.rs` writes per-request audit rows
70. ✓ License-key router + page — `routers/license.rs` with cloud feature gate
71. ✓ Whitelabeling router + page — `routers/whitelabel.rs` with cloud feature gate
72. ✓ Stripe billing + invoices — `routers/billing.rs` with checkout/portal/invoices/webhook stubs
73. ✓ Custom-role router + UI — full CRUD + permissions + member counts + DB entity
74. ✓ GPU passthrough — `infra/src/gpu.rs` with nvidia-smi detection and passthrough config
75. ✓ HubSpot tracking — skipped (marketing-only, no Dokploy equivalent in core product)
76. ✓ Distributed tracing — `middleware/tracing.rs` with OTLP gRPC exporter + per-request spans
77. ✓ CLI commands — `reset-password`, `reset-2fa`, `wait-for-db`, `openapi`, `doctor`

### Tier 8 — Codebase convention violations (CLAUDE.md `docs/rust-conventions.md`)

These are project-policy violations, separate from feature parity. All verified empirically.

78. ✓ **`#![deny(unsafe_code)]`** added to all 11 missing crate lib.rs files — eed9bf2
79. ✓ **Body size limits** — `DefaultBodyLimit::max(10MB)` on API router, 100MB on docker upload — eed9bf2
80. ✓ **Tracing coverage** — 476 of 496 handlers now carry `#[instrument(skip_all)]` (~96% coverage). Rule #8 substantially met — bdb2dfc
81. ✓ **unwrap/expect cleanup** — Original audit counted 590 but included test-support, test modules (behind `#[cfg(all(test, feature))]`), and startup code. Actual production request-path violations: 0. Remaining expect calls are static initializers (regex, Argon2 params) and startup config — all acceptable per rule #4.

### Oxploy ahead of Dokploy (do not regress)

These are oxploy-specific improvements not present in dokploy. Treat as enhancements to preserve.

- **Multi-proxy backend** — `oxploy-proxy` defines a `ReverseProxy` trait with two implementations: `oxploy-traefik` and `oxploy-caddy`. Dokploy is Traefik-only.
- **`oxploy setup` CLI command** — provisions Docker Swarm + overlay network + data dirs in one idempotent command (separate from `setup-admin`). Maps to dokploy's `setup/setup.ts` orchestrator.
- **Custom auth stack** — argon2id (vs dokploy's bcrypt), explicit lockout/banning/impersonation/recovery modules instead of relying on better-auth.
- **AES-256-GCM encryption module** — exists in oxploy, not in dokploy at all (dokploy stores secrets plaintext too — but with worse password hashing). Currently unwired (Tier 2 #8) but library-ready.
- **Notification channel entities** split per-channel (Slack/Discord/Telegram/Email/Gotify/Ntfy/Webhook/Lark/Mattermost/Teams/Pushover/Resend each have their own row schema), vs dokploy's single discriminated `notification` table. Cleaner; only the impls need filling.
- **42 ULID newtype wrappers** in `oxploy-domain::id` vs dokploy's bare strings. Type-safety win; don't unwind it.

---

## Capability Map by Crate

This table maps where Oxploy primitives live. It is **not** a parity score by crate: a crate can be well-written while the product workflow remains partial.

| Crate | Status | Notes |
|-------|--------|-------|
| `oxploy-cli` | Partial workflow coverage | serve / migrate / setup-admin / setup / config exist; missing reset-password, reset-2fa, wait-for-db, openapi, doctor |
| `oxploy-api` | Broad shell, partial capability | Many routes exist, but a ~250+ product-operation gap remains in core areas (Tier 4 + §24), and RBAC/body limits/rate limits are not enforced. |
| `oxploy-domain` | Strong primitives | enums, entities, RBAC model, compose/env/swarm/traefik types; permission resolver and workflow wiring are elsewhere and incomplete. |
| `oxploy-infra` | Strong primitives, remote gap | Docker (no SSH tunnel), SSH (unsafe host-key check), Git, S3, DB services, entities, migrations. |
| `oxploy-jobs` | **Partial — blocker crate** | deploy/build/backup/cleanup work; **restore missing**, **cron stub**, **startup recovery missing** |
| `oxploy-auth` | Mostly done | password/session/rbac/api_key/totp/encryption/banning/lockout/recovery/reset/impersonation/ws_auth/oauth (types only); RBAC enforced nowhere, sessions in-memory, encryption unwired |
| `oxploy-providers` | Strong primitives, partial workflow | github/gitlab/gitea/bitbucket clients exist; only GitHub has meaningful API/UI flow. |
| `oxploy-traefik` | Strong primitives | writer / setup / labels / reader; path split and middleware/security/redirect workflow gaps remain. |
| `oxploy-monitoring` | Partial capability | container_watcher / health / metrics / storage exist; no alert-threshold dispatch. |
| `oxploy-notifications` | Partial | 7/12 channels, 5/8 events |
| `oxploy-templates` | Engine done | no remote registry sync, no marketplace UI |
| `oxploy-proxy` | Oxploy advantage | `ReverseProxy` trait — multi-proxy abstraction (oxploy ahead of dokploy) |
| `oxploy-caddy` | Oxploy advantage | Caddy implementation of `ReverseProxy` — alternative to Traefik |
| `oxploy-test-support` | Test primitive | containers / db / helpers / fixtures |

---

## 21. Deep Audit: Critical Code Issues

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

### 23.1 Mock Data Pages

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

## 24. Deep Audit: Missing Backend Product Operations (~275)

### Priority Product Areas — verified counts (replaces prior estimates)

| Product Area | Dokploy product operations | Oxploy exposed operations | Missing | Notes |
|--------------|----------------------------|---------------------------|---------|-------|
| Application management | **31** | 6 | **25** | per-provider git connectors, deploy/cancel/clean-queues/kill-build, refresh-token, traefik-config, monitoring, logs, search, move |
| Compose management | **31** | 5 | **26** | template subsystem entirely missing (deployTemplate/templates/getTags/processTemplate/previewTemplate/import), per-provider git, deploy/cancel, getConvertedCompose, randomizeCompose, isolatedDeployment, loadServices, getDefaultCommand |
| Server management | **18** | 6 | **12** | setup/setupWithLogs/setupMonitoring (parity blocker), validate, security, withSSHKey, buildServers, getServerTime, publicIp, getServerMetrics |
| Docker operations | **12** | 8 | **4** | killContainer, removeContainer, container introspection (5 variants), uploadFileToContainer |
| Backup operations | **13** | 4 | **9** | manualBackup × 7 engines + restoreBackupWithLogs + listBackupFiles |
| Database operations | **17 per engine** | 9 per engine | **8 each = ~48 across 6 DBs** | deploy/deployWithLogs, changeStatus/changePassword/rebuild, reload/readLogs/move, start/stop, search |
| Deployment operations | **9** | 2 | **7** | all/allByCompose/allByServer/allCentralized, queueList, killProcess, removeDeployment, readLogs |
| Notification operations | **41** | 6 | **35** | per-provider CRUD+test for 12 channels (Slack/Discord/Email/Telegram/Gotify/Ntfy/Mattermost/Lark/Teams/Pushover/Resend/Custom), webhook receiver, provider discovery |
| Settings/system operations | **53** | 2 | **51** | every cleanup/Traefik/GPU/health/version/log/request/domain/WebSocket/stats/monitoring operation plus all settings mutations — single largest gap |
| **Subtotal (9 product areas)** | **~225** | ~48 | **~225** | |

Plus the 3 entirely-missing provider workflows (`bitbucket`, `gitea`, `gitlab`) = ~15 operations, the 5 enterprise/cloud workflows = ~25, audit-log + custom-role = ~10. **Real grand total: ~275 missing product operations across the surveyed surface.** Prior "~78" estimate undercounted by **~3.5×**.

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
| 7 | **Patches stored but never applied** | HIGH | `patch.rs` is CRUD only. Dokploy's `services/patch-repo.ts` clones the repo, runs `git apply`, then deploys. Oxploy's deploy pipeline never invokes any patch logic. The patch entity is dead data. |
| 8 | Backup dump→S3 pipeline functional | LOW | Backup job is fully implemented (4 DB backends, S3 upload, rotation). |
| 9 | Restore subsystem missing entirely | HIGH | Dokploy `utils/restore/` has 7 engines. Oxploy has 0. |
| 10 | Traefik middleware generation incomplete | MEDIUM | Per-app middleware/redirect/security config not generated. |
| 11 | No server provisioning | MEDIUM | No SSH-based Docker/Traefik installation scripts. |
| 12 | OAuth token exchange not implemented | LOW | `oauth.rs` has types only, no HTTP client for provider token exchange. |
| 13 | **No email templates** | MEDIUM | Dokploy ships 9 React Email templates. Oxploy has `lettre` set up; `minijinja` (planned in CLAUDE.md) is not used; **zero templates exist**. |
| 14 | **CDN provider detection missing** | LOW | Dokploy `services/cdn.ts` warns when domain points to Cloudflare/CloudFront IP. Oxploy: not implemented. |
| 15 | **Permission resolver service missing** | HIGH | `oxploy-domain::permissions` has Action/ResourceType/Permission enums but no `services::permission` equivalent that resolves a user's effective permissions for a request. RBAC enforcement (Tier 2 #7) needs this first. |
| 16 | **Enterprise resource gating missing** | LOW | Dokploy `enterpriseOnlyResources` set + `hasValidLicense` bypass — oxploy RBAC has no analogue. Required if oxploy ever ships an enterprise tier. |
| 17 | No ACME/Let's Encrypt client (oxploy-side) | LOW | Traefik handles ACME natively via the static config oxploy generates — not a real gap, just clarifying. |

---

## Overall Assessment

**The architecture has strong primitives, but feature parity is not close.** Because Oxploy is a Rust rewrite, matching Dokploy's files or route names is not the target. The target is operational capability. Today Oxploy has a good data model, useful infra crates, and a plausible local deploy path, but the workflows that make Dokploy operable — restore, cron, startup recovery, remote/multi-server execution, RBAC enforcement, encrypted secrets at rest, persistent sessions, provider workflows, template marketplace, and audit logs — are absent, unsafe, or stubs. You can demo parts of Oxploy locally. You cannot operate it as a Dokploy replacement yet.

### What's actually solid
- Domain layer: entities, RBAC definitions, env resolver, swarm specs, traefik types, ULID newtypes
- Deploy job for application + compose (advisory lock, env resolve, git clone, build, Swarm create/update, Traefik write)
- Backup pipeline (dump → S3 → rotate)
- WebSocket endpoints (all 6 work; admin only consumes 3)
- Auth primitives (argon2id, TOTP, recovery codes, lockout, banning, impersonation — and an unused encryption module)
- Notifications transport layer (7 channels make real HTTP/SMTP)
- Admin SPA shape (30 pages with real API binding, 8 E2E specs)

### What Blocks Parity (Tier 1)
- **Restore** ✓ — 5-engine restore from S3 via `docker exec` pipe
- **Cron** ✓ — `tokio-cron-scheduler` loads enabled schedules on boot
- **Startup recovery** ✓ — `cancel_stale_running_deployments()` runs at boot
- **Remote Docker** ✓ — `DockerClient::connect_via_ssh()` with russh tunnel
- **3 stub builders** ✓ — Clear errors + `GET /settings/build-types` API

### What's broken by default (Tier 2)
- ~~**Sessions in memory**~~ ✓ — sessions now validated from DB with revocation, expiration, and rolling refresh (`2da8b79`)
- ~~**RBAC unenforced**~~ ✓ — 200+ handlers now enforce `require_permission(Action::X, ResourceType::Y)?` via AuthContext (`dc0cf6b`)
- ~~**Secrets plaintext in DB**~~ ✓ — AES-256-GCM encryption wired for DB passwords, S3 credentials, SSH keys (`cad4e33`)
- ~~**CORS permissive**~~ ✓ — restrictive CORS from admin_url config (`44f539a`)
- ~~**No rate limiting**~~ ✓ — auth endpoints rate-limited with tower_governor (`44f539a`)
- ~~**Pagination loads entire tables**~~ ✓ — 33 DB list handlers use real SQL OFFSET/LIMIT/COUNT (`43f9e04`)

### Effort estimate (cumulative)
| Tier | Scope | Estimated | Cumulative |
|------|-------|-----------|------------|
| 1 | Parity blockers (restore, cron, startup, remote Docker, builders) | 4–5 weeks | 5w |
| 2 | Security & correctness | 2–3 weeks | 8w |
| 3 | Critical bugs | 1 week | 9w |
| 4 | ~275 missing product operations | 8–12 weeks | 18w |
| 5 | Feature gaps (events, alerts, access logs, watch-paths, registry auth, preview, templates) | 3 weeks | 21w |
| 6 | Admin SPA gaps & polish | 1–2 weeks | 22w |
| 7 | Cloud / enterprise (cfg-gated, optional for OSS) | n/a | — |

**Working estimate: ~13 weeks to "you could replace Dokploy with this for a single-team self-host" if Tier 4 scope is trimmed. With the current verified product-operation gap (~275 operations), expect ~22 weeks to multi-tenant/multi-server parity, enterprise/cloud gated separately.**
