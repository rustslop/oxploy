# Architecture

> Single-binary, single-database, file-config reverse proxy. The Rust core hosts the HTTP API, the WebSocket endpoints, the apalis worker pool, the cron scheduler, and the metrics collector all in one process. Traefik runs out-of-process and reads YAML files we generate. The admin is a static Svelte SPA served by the same Rust binary.

## High-level diagram

```
┌──────────────────────────────────────────────────────────────────────────────┐
│                                Browser / CLI                                 │
│   ┌──────────────────────┐          ┌────────────────────────┐               │
│   │ Svelte 5 SPA (admin) │          │ oxploy-cli (operator)  │               │
│   │ TanStack Q/F/T       │          │ migrate / reset-2fa /  │               │
│   │ shadcn-svelte        │          │ reset-password / serve │               │
│   └──────────┬───────────┘          └────────────┬───────────┘               │
│              │ HTTPS + WSS (same origin)         │ direct DB / process       │
└──────────────┼─────────────────────────────────────────────────────────────-─┘
               │                                   │
               ▼                                   ▼
┌──────────────────────────────────────────────────────────────────────────────┐
│ Traefik  (entrypoints :80 / :443)                                            │
│   reads /etc/dokploy/traefik/traefik.yml + /dynamic/{appName}.yml            │
└──────────────────────┬───────────────────────────────────────────────────────┘
                       │ proxies /admin and /api/* to the core
                       ▼
┌──────────────────────────────────────────────────────────────────────────────┐
│ oxploy-cli (single binary)                                                   │
│  ┌─────────────────┐  ┌────────────────┐  ┌────────────────┐                 │
│  │  axum router    │  │  apalis worker │  │ cron scheduler │                 │
│  │  + extractors   │  │  pool          │  │ (tokio-cron)   │                 │
│  │  + WS handlers  │  │  (deploy,      │  │                │                 │
│  │  + utoipa docs  │  │   build,       │  │                │                 │
│  │                 │  │   backup,      │  │                │                 │
│  │                 │  │   monitor,     │  │                │                 │
│  │                 │  │   cleanup)     │  │                │                 │
│  └────────┬────────┘  └────────┬───────┘  └───────┬────────┘                 │
│           └─────────┬──────────┴──────────────────┘                          │
│                     ▼                                                        │
│           ┌──────────────────────┐                                           │
│           │      AppState        │                                           │
│           │  db   docker  jobs   │                                           │
│           │  ssh  mailer  s3     │                                           │
│           │  traefik_writer      │                                           │
│           └──────────┬───────────┘                                           │
└──────────────────────┼───────────────────────────────────────────────────────┘
                       │
   ┌───────────────────┼─────────────────────┬──────────────────┬─────────────┐
   ▼                   ▼                     ▼                  ▼             ▼
┌────────┐      ┌─────────────┐       ┌──────────────┐    ┌───────────┐  ┌────────┐
│Postgres│      │ bollard →   │       │ git2 → repos │    │ russh →   │  │S3/R2/  │
│(state, │      │ Docker      │       │ on disk      │    │ remote    │  │MinIO   │
│ jobs,  │      │ daemon /    │       │              │    │ servers   │  │(backups)│
│ audit) │      │ Swarm       │       │              │    │ (PTY,SFTP)│  │        │
└────────┘      └─────────────┘       └──────────────┘    └───────────┘  └────────┘
```

## Crate responsibility

The `core/` Cargo workspace contains 11 member crates. Each crate owns one concern; cross-crate calls go through the public API of the dependency, never through siblings of the dependency's internals.

| Crate | Owns | Depends on |
|---|---|---|
| `oxploy-domain` | Pure types and pure logic. `BuildType`, `Compose`, `EnvResolver`, `TraefikDynamic`, `Permission`, `DokployPath`, ULID newtypes. No I/O. | `serde`, `serde_yaml`, `thiserror`, `time`, `ulid` |
| `oxploy-auth` | Argon2 hashing, opaque session tokens, cookie format, TOTP, recovery codes, password reset, RBAC matrix, OAuth providers, API keys. | `oxploy-domain`, `argon2`, `rand`, `totp-rs`, `cookie` |
| `oxploy-providers` | GitHub/GitLab/Gitea/Bitbucket clients, Git raw HTTPS+SSH, Docker registry. Uniform `GitProviderKind` enum dispatch. | `oxploy-domain`, `octocrab`, `reqwest`, `git2` |
| `oxploy-traefik` | Traefik dynamic config types, YAML serializer, atomic file writer, naming functions (`app_router_name`, `auth_middleware_name`, etc.). | `oxploy-domain`, `serde_yaml`, `tempfile` |
| `oxploy-templates` | Template manifest schema, variable helpers (`${domain}`, `${base64:N}`, `${jwt:secret:payload}`, etc.), template fetcher. | `oxploy-domain`, `serde`, `toml`, `reqwest` |
| `oxploy-notifications` | Slack/Telegram/Discord/Lark/Email/Gotify/ntfy/CustomWebhook senders. Trigger dispatch. | `oxploy-domain`, `oxploy-infra` (for SMTP), `reqwest` |
| `oxploy-monitoring` | Stats collection. Free-tier JSON file rotation; paid-tier Postgres ingestion. Threshold alerts. | `oxploy-domain`, `oxploy-infra`, `oxploy-notifications`, `bollard`, `sysinfo` |
| `oxploy-infra` | SeaORM entities + migrations, `bollard::Docker` wrapper, `git2` clone wrapper, `russh` client, file system ops, S3 wrapper, child-process spawner with stream capture. | `oxploy-domain`, `sea-orm`, `bollard`, `git2`, `russh`, `aws-sdk-s3`, `tokio` |
| `oxploy-jobs` | apalis workers: `DeployJob`, `BuildJob`, `BackupJob`, `VolumeBackupJob`, `MonitoringJob`, `CleanupJob`, `ScheduleJob`. Per-server advisory-lock layer. | `oxploy-domain`, `oxploy-infra`, `oxploy-providers`, `oxploy-templates`, `oxploy-traefik`, `oxploy-notifications`, `apalis` |
| `oxploy-api` | Axum router tree (one router per Dokploy tRPC router), extractors (`AuthSession`, `OrgContext`, `RequireRole`, `RequirePermission`, `JsonValidated`, `RateLimited`), WebSocket handlers, utoipa OpenAPI gen, RFC 9457 error mapping. | `oxploy-domain`, `oxploy-auth`, `oxploy-infra`, `oxploy-jobs`, `axum`, `utoipa` |
| `oxploy-cli` | Binary entry point. Reads config (figment), builds `AppState`, mounts axum + workers + scheduler, handles signals. clap subcommands: `serve`, `migrate`, `reset-2fa`, `reset-password`, `openapi`. | All other oxploy crates, `clap`, `figment`, `tokio` |
| `oxploy-test-support` | Test fixtures: `TestDb` (Postgres testcontainer + migrations), `TestServer` (axum on random port), `FakeDocker`, seed helpers. dev-dep only. | `oxploy-infra`, `testcontainers`, `wiremock` |

## Request flow: typical authenticated REST call

A `POST /api/v1/application/create` from the admin SPA traverses the system as follows:

1. **Traefik** terminates TLS on `:443` and routes to the core's HTTP listener (any internal port; Traefik proxies same-origin so the SPA's session cookie travels untouched).
2. **Axum router** (`oxploy-api::routers::application`) dispatches `POST /create` to its handler.
3. **`AuthSession` extractor** reads the `__Host-oxploy_session` cookie, hashes it with SHA-256, queries `sessions` via `oxploy-infra::db`, returns 401 if absent/expired/revoked. Loads the user.
4. **`OrgContext` extractor** reads `X-Organization-Id` header (or falls back to the user's default org), validates the user is a member.
5. **`RequirePermission<CreateService>` extractor** loads the user's permission set via `oxploy-auth::rbac::resolve_permissions(user, org)` and checks the flag. 403 on miss.
6. **`JsonValidated<CreateApplication>` extractor** parses the body, runs `garde::Validate::validate(&body)`. On failure, returns 422 with field-level problem+json.
7. **Handler** opens a SeaORM transaction, inserts the application row, inserts default ports/domains/env in the same tx, commits.
8. **Notification dispatch** (fire-and-forget) sends `org_resource_created` to configured channels.
9. **Audit log** insert via the `tower::Layer<AuditLogLayer>` wrapping the route.
10. **Response**: `201 Created` with the new application's ULID. tracing span `application.create` closed, latency exported to Prometheus.

## Deploy flow: end-to-end

A user clicking "Deploy" on an application — the most complex single user action.

1. **HTTP**: SPA `POST /api/v1/application/{id}/deploy`. Same auth/permission stack as above, plus `RequirePermission<DeployService>`.
2. **Enqueue**: handler inserts a row into `apalis_jobs` with payload `DeployJob::Application { application_id, kind: Deploy, title_log, description_log }`. Returns `202 Accepted` with the deployment ULID.
3. **Worker pickup**: an apalis worker (`oxploy-jobs::deploy`) polls Postgres, takes the job under a row lock. The `AdvisoryLockLayer` grabs `pg_try_advisory_xact_lock(hash(server_id))` to enforce one deployment per server (Dokploy parity). If the lock is held, the job re-queues with backoff.
4. **Status update**: the deployment row transitions `idle → running`. A `Deployment` insert creates the log file at `/etc/dokploy/logs/{appName}/{appName}-{ts}.log`. WebSocket subscribers on `/ws/listen-deployment?id={deploymentId}` start receiving lines via a `tokio::sync::broadcast` channel keyed on the deployment ULID.
5. **Source fetch**: `oxploy-providers` clones the repo. `git2` is given a callbacks struct that injects credentials from the configured git provider (GitHub installation token, GitLab OAuth bearer, Bitbucket app password, raw SSH key). Sparse checkout if `paths` is set; submodules if requested; LFS via the system `git-lfs` filter.
6. **Builder dispatch**: `match application.build_type { Nixpacks => ... }` selects an `enum BuilderImpl` variant. Each variant implements `async fn execute(ctx, log) -> Result<ImageRef>`:
   - **Nixpacks** spawns `nixpacks build` with `--cache-key` derived from the secrets hash (SHA-256 of sorted env keys).
   - **Railpack** spawns `railpack build`.
   - **Dockerfile** uses bollard's `image::build_image` stream with BuildKit secrets (`--secret type=env,id={key}`).
   - **Buildpacks (Heroku/Paketo)** spawns `pack build`.
   - **Static** templates an Nginx Dockerfile and calls the Dockerfile path.
   - **Compose** is a different path entirely (no single image).
7. **Push**: if `registry_id` is configured, the image is tagged and pushed via bollard `image::push_image`.
8. **Service spec**: `oxploy-domain::swarm::ServiceSpec` is built with our defaults baked in: `UpdateConfig { parallelism: 1, order: StartFirst, delay: 0, failure_action: Pause, monitor: 5s, max_failure_ratio: 0.0 }` and the application's resources/health-check/placement/labels.
9. **Apply to Swarm**: bollard `service::update_service` increments the version + `ForceUpdate` counter. New tasks start before old tasks stop (zero-downtime).
10. **Traefik file write**: `oxploy-traefik::write_app_config(app)` builds a `TraefikDynamic` value, serializes to YAML, writes via `tempfile::NamedTempFile::persist` (atomic rename) to `/etc/dokploy/traefik/dynamic/{appName}.yml`. Traefik's file-provider notices the change and hot-reloads within a second.
11. **Health check**: bollard polls `service::inspect_service` until tasks reach `Running`. If `FailureAction::Rollback` was set on this app, a Swarm-level rollback fires automatically; otherwise the app is marked `error` and notification dispatch sends `app_build_error`.
12. **Notification**: success or error notification fans out via `oxploy-notifications` (Discord/Slack/Telegram/Email/etc.).
13. **Status terminal**: the deployment row transitions to `done` or `error`. The log file is closed; broadcast channel drops. Old deployments past N=10 are pruned (Dokploy parity).

## WebSocket flow: container shell

A user clicks "Open shell" on a running container.

1. **WS upgrade**: SPA opens `wss://oxploy.example/ws/docker-container-terminal?container={id}` with `Sec-WebSocket-Protocol: bearer.{api_key}` (or relies on cookie).
2. **Auth**: `oxploy-api::ws::auth` validates the subprotocol or cookie via the same `AuthSession` machinery.
3. **PTY allocation**: handler asks bollard for `container::create_exec` with `Tty: true`, then `start_exec` returning a duplex stream. A `portable-pty` size is set from `?cols=&rows=` query params.
4. **Bridge**: `tokio::select!` between the WS sink/stream and the bollard exec stream. `bytes::Bytes` flows in both directions; SIGWINCH messages from the SPA (resize) translate to `resize_exec`.
5. **Keepalive**: every 45 s a ping frame is sent (matches Dokploy). Disconnect closes both ends.

## Config & secrets

- All env vars prefixed `OXPLOY_*`; figment also reads `oxploy.toml` if present in `$XDG_CONFIG_HOME/oxploy/` or `/etc/oxploy/`.
- Secrets at rest in the database are encrypted with the server-wide `OXPLOY_DATA_KEY` (AES-256-GCM via the `aes-gcm` crate). Per-row nonce, no key rotation in v1 (planned for v2).
- The `KeyRing` type in `AppState` exposes typed accessors; raw key bytes never leave its `Drop` impl.

## Process lifecycle

- `oxploy serve` is the long-running mode. It spawns:
  - axum on `OXPLOY_PORT` (default 3000)
  - N apalis workers (default `num_cpus`)
  - cron scheduler (one task)
  - monitoring collector (one task per local Docker daemon + one per remote server, polling on a tick)
- `tokio::signal` listens for `SIGTERM`/`SIGINT`. Shutdown order:
  1. axum stops accepting new connections (existing requests drain on a 30 s timeout).
  2. apalis stops claiming new jobs (in-flight jobs run to completion or 60 s timeout).
  3. cron is cancelled.
  4. DB pool closes.
  5. Traefik unaware — its config files remain valid.

## Why a single binary

- One process to deploy, one set of metrics, one log stream. Eliminates the "which container failed" debugging tax that the Dokploy multi-app architecture (`apps/api`, `apps/schedules`, `apps/monitoring`) imposes.
- Cross-crate calls are direct function calls; no in-cluster RPC.
- Workers share the SeaORM connection pool with the API. No double-pooling.
- If we ever need to split, the crate boundaries already exist; promoting a crate to its own binary is mechanical.
