# API Reference (Seed)

> **Status**: Seed catalog. Once `oxploy-api` is implemented, the canonical reference is regenerated from `utoipa` annotations and replaces this file's REST section. The WebSocket section is hand-maintained because WS protocols are not covered by OpenAPI.
>
> **Source of truth for the seed**: `dokploy/openapi.json` (Dokploy's tRPC → OpenAPI conversion, 450 paths). The full per-endpoint detail (request body schemas, response schemas, parameters) lives in that file; reproducing all 450 paths here would be redundant. This document instead lists the *resource groups*, the *path mapping rule*, and the *WebSocket protocols* — anything an implementer needs that isn't already in `openapi.json`.

---

## 1. URL convention

Dokploy ships endpoints as `tRPC` procedures: `/{router}.{procedure}` (dot-separated). Oxploy uses REST verbs against `/api/v1/{resource}/{action-or-id}` because:

- REST verbs let utoipa emit a clean OpenAPI document.
- The admin SPA and any third-party CLI consume HTTP semantics natively (`PUT` for replace, `PATCH` for partial, `DELETE` for delete).
- WebSocket subprotocols compose with cookie auth on the same origin without CORS gymnastics.

**Mapping rule**: Dokploy `/{router}.{procedure}` → Oxploy `{METHOD} /api/v1/{router}/{procedure-or-action}` (router stays singular, procedure becomes a kebab-case path segment, verb chosen by semantics):

| Procedure suffix | Method | Path |
|---|---|---|
| `.create` | `POST` | `/api/v1/{router}` |
| `.one` / `.get` | `GET` | `/api/v1/{router}/{id}` |
| `.all` / `.list` | `GET` | `/api/v1/{router}` |
| `.update` | `PATCH` | `/api/v1/{router}/{id}` |
| `.remove` / `.delete` | `DELETE` | `/api/v1/{router}/{id}` |
| `.duplicate` | `POST` | `/api/v1/{router}/{id}/duplicate` |
| `.deploy`, `.stop`, `.start`, `.redeploy`, `.reload` | `POST` | `/api/v1/{router}/{id}/{action}` |
| Other named actions (e.g. `saveEnvironment`, `markRunning`) | `POST` | `/api/v1/{router}/{id}/{kebab-action}` |

Example translations:

| Dokploy | Oxploy |
|---|---|
| `POST /application.create` | `POST /api/v1/application` |
| `GET /application.one?applicationId=...` | `GET /api/v1/application/{id}` |
| `POST /application.deploy` | `POST /api/v1/application/{id}/deploy` |
| `POST /application.saveEnvironment` | `POST /api/v1/application/{id}/save-environment` (or `PATCH /api/v1/application/{id}` if the call body matches the partial update) |
| `GET /docker.getContainers` | `GET /api/v1/docker/containers` |
| `POST /admin.setupMonitoring` | `POST /api/v1/admin/setup-monitoring` |

---

## 2. Resource groups (450 endpoints across 43 groups)

Each row corresponds to one Axum router file; see `parity-matrix.md` § 2 for the file mapping. Endpoint count is from `dokploy/openapi.json`.

| # | Resource group | Endpoints | Axum router file |
|---|---|---|---|
| 1 | `settings` | 49 | `oxploy-api/src/routers/settings.rs` |
| 2 | `notification` | 38 | `oxploy-api/src/routers/notification.rs` |
| 3 | `application` | 29 | `oxploy-api/src/routers/application.rs` |
| 4 | `compose` | 28 | `oxploy-api/src/routers/compose.rs` |
| 5 | `user` | 18 | `oxploy-api/src/routers/user.rs` |
| 6 | `server` | 16 | `oxploy-api/src/routers/server.rs` |
| 7 | `redis` | 14 | `oxploy-api/src/routers/redis.rs` |
| 8 | `postgres` | 14 | `oxploy-api/src/routers/postgres.rs` |
| 9 | `mysql` | 14 | `oxploy-api/src/routers/mysql.rs` |
| 10 | `mongo` | 14 | `oxploy-api/src/routers/mongo.rs` |
| 11 | `mariadb` | 14 | `oxploy-api/src/routers/mariadb.rs` |
| 12 | `patch` | 12 | `oxploy-api/src/routers/patch.rs` |
| 13 | `backup` | 11 | `oxploy-api/src/routers/backup.rs` |
| 14 | `sso` | 10 | `oxploy-api/src/routers/sso.rs` (folded into `auth`) |
| 15 | `organization` | 10 | `oxploy-api/src/routers/organization.rs` |
| 16 | `domain` | 9 | `oxploy-api/src/routers/domain.rs` |
| 17 | `ai` | 9 | `oxploy-api/src/routers/ai.rs` |
| 18 | `project` | 8 | `oxploy-api/src/routers/project.rs` |
| 19 | `gitea` | 8 | `oxploy-api/src/routers/gitea.rs` |
| 20 | `deployment` | 8 | `oxploy-api/src/routers/deployment.rs` |
| 21 | `stripe` | 7 | `oxploy-api/src/routers/stripe.rs` (`cfg(feature = "cloud")`) |
| 22 | `registry` | 7 | `oxploy-api/src/routers/registry.rs` |
| 23 | `gitlab` | 7 | `oxploy-api/src/routers/gitlab.rs` |
| 24 | `environment` | 7 | `oxploy-api/src/routers/environment.rs` |
| 25 | `docker` | 7 | `oxploy-api/src/routers/docker.rs` |
| 26 | `bitbucket` | 7 | `oxploy-api/src/routers/bitbucket.rs` |
| 27 | `volumeBackups` | 6 | `oxploy-api/src/routers/volume_backups.rs` |
| 28 | `sshKey` | 6 | `oxploy-api/src/routers/ssh_key.rs` |
| 29 | `schedule` | 6 | `oxploy-api/src/routers/schedule.rs` |
| 30 | `mounts` | 6 | `oxploy-api/src/routers/mount.rs` |
| 31 | `licenseKey` | 6 | `oxploy-api/src/routers/license_key.rs` (`cfg(feature = "cloud")`) |
| 32 | `github` | 6 | `oxploy-api/src/routers/github.rs` |
| 33 | `destination` | 6 | `oxploy-api/src/routers/destination.rs` |
| 34 | `security` | 4 | `oxploy-api/src/routers/security.rs` |
| 35 | `redirects` | 4 | `oxploy-api/src/routers/redirects.rs` |
| 36 | `previewDeployment` | 4 | `oxploy-api/src/routers/preview_deployment.rs` |
| 37 | `port` | 4 | `oxploy-api/src/routers/port.rs` |
| 38 | `cluster` | 4 | `oxploy-api/src/routers/cluster.rs` |
| 39 | `certificates` | 4 | `oxploy-api/src/routers/certificate.rs` |
| 40 | `swarm` | 3 | `oxploy-api/src/routers/swarm.rs` |
| 41 | `rollback` | 2 | `oxploy-api/src/routers/rollbacks.rs` |
| 42 | `gitProvider` | 2 | `oxploy-api/src/routers/git_provider.rs` |
| 43 | `drop-deployment` | 1 | (merged into `application` router) |
| 44 | `admin` | 1 | `oxploy-api/src/routers/admin.rs` |

**Total: 450 endpoints** — this is the floor; auth (`/api/v1/auth/login` etc.) and `/health`/`/metrics`/`/openapi.json` are net-new and add ≈ 10.

---

## 3. Authentication

### Session cookie (admin SPA)
- Cookie name: `__Host-oxploy_session`.
- Attributes: `Secure; HttpOnly; SameSite=Lax; Path=/`.
- Value: opaque token, base64url(32 random bytes). The DB stores `SHA-256(token)`.
- Expiry: 3 days from issue. Sliding update: every request older than 24 h re-issues a new token (rolling refresh).
- Sent on every API call same-origin; the admin SPA never reads the cookie.

### API key (CLI / third-party)
- Header: `Authorization: Bearer {key}` *or* `x-api-key: {key}` (the latter for parity with Dokploy).
- Value: base64url(32 random bytes), prefixed with `oxploy_pat_`. Only the prefix and `SHA-256(key)` are stored.
- Scopes: `read`, `write`, `admin`, plus per-resource `accessed_*` arrays mirroring the RBAC table.
- Rate limit: per-key token bucket (`tower_governor`), defaults `max_requests=100`, `refill_amount=100`, `refill_interval=60s`.

### WebSocket
- Same-origin: send the session cookie as usual.
- Cross-origin / CLI: `Sec-WebSocket-Protocol: bearer.{api_key}` subprotocol header. The handler accepts the subprotocol on upgrade.

### MFA / 2FA
- TOTP enrollment: `POST /api/v1/auth/2fa/enroll` returns `{ secret, qr_png_b64, recovery_codes: [..10] }`.
- Verification: `POST /api/v1/auth/2fa/verify { code }` enables 2FA.
- Login: if 2FA is enabled, `POST /api/v1/auth/login { email, password }` returns `403 mfa_required`; the SPA then prompts and calls `POST /api/v1/auth/2fa/challenge { code or recovery_code }`.
- Disable: `POST /api/v1/auth/2fa/disable { password }`.
- Reset (locked-out): `oxploy reset-2fa --user EMAIL` from the CLI.

---

## 4. Standard error format

Every error response is RFC 9457 `application/problem+json`:

```json
{
  "type": "https://docs.oxploy.dev/errors/permission-denied",
  "title": "Permission denied",
  "status": 403,
  "detail": "Role member cannot delete services",
  "instance": "/api/v1/application/01HV3X1RFQ8Y2X9MQ8N7G7G4VJ",
  "code": "PERMISSION_DENIED",
  "fields": {
    "applicationId": "must reference a service the caller can delete"
  }
}
```

Status codes used:

| Status | Meaning |
|---|---|
| `400` | Malformed request (JSON parse error, invalid path) |
| `401` | Missing or invalid auth |
| `403` | Authenticated but lacks permission |
| `404` | Resource not found in the caller's organization |
| `409` | Conflict (duplicate name, container collision, concurrent edit) |
| `422` | Validation error (`fields` map populated by `garde`) |
| `429` | Rate-limited (per-key or per-IP) |
| `500` | Unexpected (generic; details only with `OXPLOY_VERBOSE_ERRORS=1`) |
| `502` | Upstream failure (Docker daemon unreachable, Git provider returning 5xx) |
| `503` | Backpressure (job queue saturated, deploying-on-this-server lock held) |

`code` field uses SCREAMING_SNAKE for machine matching; `fields` is populated for `422` only.

---

## 5. WebSocket endpoints

Six endpoints; each lives at `/ws/{name}`. Auth as described in § 3.

### `/ws/terminal` — SSH terminal to a remote server
- **Direction**: bidirectional.
- **Query params**: `serverId`, optional `cols`, `rows`.
- **Frame format (client → server)**:
  - `text` frames: raw stdin bytes.
  - JSON control frames: `{"type":"resize","cols":N,"rows":N}` for SIGWINCH.
- **Frame format (server → client)**:
  - `binary` frames: raw stdout/stderr bytes (combined).
- **Lifecycle**: server SSHs to `{serverId}` via `russh`, allocates a PTY, bridges. Closes when either side hangs up.
- **Keepalive**: ping every 45 s; pong required within 30 s or close.
- **Originating Dokploy file**: `dokploy/apps/dokploy/server/wss/terminal.ts`.

### `/ws/docker-container-logs` — container logs (read-only)
- **Direction**: server → client only.
- **Query params**: `containerId`, optional `tail` (default 200), `since` (RFC3339), `follow` (default `true`).
- **Frame format (server → client)**: `text` frames; one frame per log line, each prefixed with `[90m{rfc3339}[0m ` (timestamp dimmed via ANSI for terminal viewers; SPA strips ANSI for the table view).
- **Lifecycle**: bollard `container::logs` stream → broadcast.
- **Originating Dokploy file**: `dokploy/apps/dokploy/server/wss/docker-container-logs.ts`.

### `/ws/docker-container-terminal` — `docker exec` shell
- **Direction**: bidirectional.
- **Query params**: `containerId`, optional `cmd` (default `/bin/sh`), `cols`, `rows`.
- **Frame format**: same as `/ws/terminal` (stdin text + resize JSON; stdout binary).
- **Lifecycle**: bollard `container::create_exec` with `Tty: true`, `start_exec` → tokio bridge.
- **Originating Dokploy file**: `dokploy/apps/dokploy/server/wss/docker-container-terminal.ts`.

### `/ws/listen-deployment` — tail a deployment log
- **Direction**: server → client only.
- **Query params**: `deploymentId` (required).
- **Frame format**: `text` frames; each frame is one or more log lines (best-effort; coalesced under high throughput). A terminal frame `{"type":"end","status":"done|error"}` closes the stream.
- **Lifecycle**: opens `/etc/dokploy/logs/{appName}/{appName}-{ts}.log` for tail, subscribes to the per-deployment broadcast for new lines, closes on terminal status.
- **Originating Dokploy file**: `dokploy/apps/dokploy/server/wss/listen-deployment.ts`.

### `/ws/listen-docker-stats-monitoring` — container stats
- **Direction**: server → client only.
- **Query params**: `containerId` (or `appName` for app-aware container resolution).
- **Frame format**: `text` JSON frames at ~1.3 s cadence:
  ```json
  {"ts":"2026-05-11T06:55:00Z","cpu_pct":12.4,"mem_pct":3.8,"mem_used":"412MiB","mem_total":"10.2GiB","net_in":"1.2MB","net_out":"450KB","block_in":"0B","block_out":"4.0MB"}
  ```
- **Lifecycle**: bollard `container::stats` stream → format → forward.
- **Originating Dokploy file**: `dokploy/apps/dokploy/server/wss/docker-stats.ts`.

### `/ws/drawer-logs` — multiplexed drawer log view
- **Direction**: server → client only.
- **Query params**: `subscriptions` (comma-separated keys: `{appId}`, `{deploymentId}`, `{containerId}`).
- **Frame format**: JSON envelope `{"key":"<subscription>","line":"<text>"}`; lets the SPA show multiple sources in one drawer.
- **Lifecycle**: server fans in from per-key broadcasts; closes on disconnect.
- **Originating Dokploy file**: `dokploy/apps/dokploy/server/wss/drawer-logs.ts`.

---

## 6. Versioning & stability

- Path prefix is `/api/v1/...`. Breaking changes bump to `/api/v2/`; both versions can coexist for a deprecation window of 6 months.
- Within v1, fields are added freely; existing fields are never removed or retyped (only renamed via additive then deprecated-then-removed three-step over two releases).
- WebSocket frame formats are versioned via the URL query param `?v=2` if needed; absent param means v1.
- The OpenAPI document at `/api/v1/openapi.json` is the contract. The admin SPA's TypeScript client is generated from it (`bun -C admin run gen:api`), so any contract drift breaks the admin build first — by design.

---

## 7. Operational endpoints (not in OpenAPI)

| Path | Method | Purpose |
|---|---|---|
| `/health` | `GET` | Liveness; returns `200 ok` if the process is alive |
| `/ready` | `GET` | Readiness; returns `200 ok` only when DB pool is connected and the migration check passed |
| `/metrics` | `GET` | Prometheus exposition format |
| `/openapi.json` | `GET` | utoipa-generated spec |
| `/docs` | `GET` | swagger-ui (gated by `OXPLOY_DOCS_PUBLIC`; defaults to off) |
| `/admin/*` | `GET` | Static SPA assets (when not behind a separate edge) |
