# Architecture

Where the code is today, and where it needs to go. For the reasoning, see [decisions](decisions.md).

## Target

```
                   Browser (Svelte SPA) · CLI · MCP · API tokens
                                      │  REST /api/v1 + WebSocket
┌─────────────────────────────────────▼──────────────────────────────────────┐
│ oxploy binary                                                              │
│                                                                            │
│  oxploy-api      routers, auth, RBAC, OpenAPI, WebSocket streams           │
│       │ enqueue                                                            │
│  job table ──► oxploy-jobs     workers, cron, deploy, build, backup        │
│       │              │                                                     │
│       │              ▼                                                     │
│       │        ServerContext    the only route to Docker, shell and files  │
│       │         │          │                                               │
│  Postgres   local socket   SSH tunnel                                      │
└─────────────────────────────────┬───────────────────────┬──────────────────┘
                                  │                       │
                          ┌───────▼───────┐       ┌───────▼───────┐
                          │ This server   │       │ Remote server │
                          │ Traefik/Caddy │       │ Traefik/Caddy │
                          │ Swarm or plain│       │ Swarm or plain│
                          │ Docker        │       │ Docker        │
                          │               │       │ optional agent│──► pushes metrics
                          └───────────────┘       └───────────────┘
```

## Crates

| Crate | Responsibility | Lines | Change needed |
|---|---|---:|---|
| `oxploy-cli` | Binary entry, `serve`, `setup`, admin commands | 3,184 | Fix setup (P00.S09) |
| `oxploy-api` | Routers, auth extractors, WebSocket | 53,849 | Enqueue instead of spawn (P02). Lose `state.docker` (P03). One generic DB router (P07) |
| `oxploy-domain` | Pure types and logic, no I/O | 10,528 | Stay pure |
| `oxploy-infra` | SeaORM, Docker, Git, SSH, S3 | 20,151 | Add `ServerContext` (P03) |
| `oxploy-jobs` | Deploy, build, backup, restore, scheduler | 9,454 | Add queue (P02). Split `deploy.rs` as it changes |
| `oxploy-auth` | Passwords, sessions, RBAC, TOTP, OAuth | 3,882 | Add passkeys, SAML (P14) |
| `oxploy-providers` | GitHub, GitLab, Gitea, Bitbucket clients | 5,205 | Token lifecycle (P10). Secret managers (P15) |
| `oxploy-proxy` | `ReverseProxy` trait | 773 | Becomes the deploy-path API (P09) |
| `oxploy-traefik` | Traefik config | 2,545 | Fix file keys (P00.S09) |
| `oxploy-caddy` | Caddy config | 299 | Grows to full support (P09) |
| `oxploy-monitoring` | Stats, thresholds, access logs | 1,941 | Agent data, drains (P12) |
| `oxploy-notifications` | 12 channels, fan-out | 3,700 | Events, throttling (P13) |
| `oxploy-templates` | Template engine and registry | 2,898 | Magic variables, catalog (P06) |
| `oxploy-test-support` | Test fixtures | 1,637 | Real Postgres (P01) |
| `oxploy-e2e` | End-to-end runner and scenarios (`just e2e`), which replaced the smoke script of P00.S09 | 7,847 | The suite in CI (P01.S09); the plans after P01 add their scenarios to `core/crates/oxploy-e2e/src/scenarios` |
| `oxploy-cloud` | Hetzner, Vultr, DigitalOcean, Hostinger: one `CloudProvider` enum that dispatches every call | | P11.S08 adds the three after Hetzner behind the enum (P11.S07) |
| *new* `oxploy-agent` | Optional metrics agent | | P12.S01 |

## Data model

The hierarchy is the same in both upstreams, under different names, so it merges cleanly.

```
Organization (Coolify: Team)
└── Project
    └── Environment
        ├── Application
        ├── Compose (Coolify: Service)
        └── Database
Server ── Network (Coolify: Destination)
```

Terms to watch:

- **Destination** means an S3 target here (Dokploy's meaning). Coolify's "destination" is a Docker network, which we call a **network**.
- **Service** in Coolify is a compose stack, which we call **compose**.

## How a deploy works

**Today:** the router spawns a task, which runs in the API process on the local Docker daemon, whatever server the app has set. It reports `done` once the service is created.

**Target:**

1. The router validates and inserts a `job` row, then returns `202` with the id.
2. A worker claims it when its server is under the concurrency limit.
3. `ServerContext::resolve` connects to the right server.
4. Clone, patch and build run on the target or the build server.
5. The container spec is built by a pure function, from every stored setting.
6. Deploy on the server's runtime target, and write the proxy config on that server.
7. Wait until the container is healthy. Failure leaves the old version running.
8. Set the final status through the single transition function, then notify.

## Security boundaries

| Boundary | Rule |
|---|---|
| Browser to API | Session cookie (`__Host-`), or a scoped API token |
| WebSocket | Same auth. Sessions re-checked every 30 seconds |
| Secrets at rest | AES-256-GCM with `OXPLOY_DATA_KEY` |
| Secrets in logs | Redacted before they reach disk or the stream (P15.S03) |
| User input to shell | `Command::arg` only, never string concatenation |
| Webhooks | Signed, and fail closed when unsigned |
| Outbound URLs | SSRF-guarded via `url_guard` (no metadata/link-local literals, no followed redirects); residual DNS-to-private is documented in the [threat model](status/threat-model.md) |
| Docker socket | Treat anyone who can deploy as root on that server, and say so in the docs |
