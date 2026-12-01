# P03 — Multi-server execution

**Depends on:** P00, P01, P02

**Goal:** every operation runs on the server the resource belongs to.

**Why this is urgent:** selecting a remote server does not deploy there today. The deploy handler passes the local client (`core/crates/oxploy-api/src/routers/application.rs:633`), and `server_id` only feeds the lock and concurrency counters (`core/crates/oxploy-jobs/src/deploy.rs:267`). The app lands on the Oxploy host with no error, which the smoke script of P00.S09 demonstrated and `just e2e smoke` still reports as its known bug `remote server routing` (P03.S02). Routers use `state.docker` 124 times; `connect_via_ssh` has one caller, for build servers (`core/crates/oxploy-jobs/src/deploy.rs:1739`).

**Done means:** a two-node E2E proves each resource type lands on, and is operated on, the correct node.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| EXE-001 | One `ServerContext` for Docker, shell and files | O | ❌ | Traits exist in `core/crates/oxploy-infra/src/process.rs:44`, but each caller wires its own | P03.S01 |
| EXE-002 | Application deploy honors its server | DC | ❌ | `core/crates/oxploy-api/src/routers/application.rs:633` always passes the local client. Live: an app on an unroutable server reported `done` and ran locally | P03.S02 |
| EXE-003 | Compose deploy honors its server | DC | ❌ | Same pattern: `core/crates/oxploy-api/src/routers/compose.rs:614` | P03.S02 |
| EXE-004 | Database lifecycle honors its server | DC | ❌ | `core/crates/oxploy-api/src/routers/postgres.rs:198`; `deploy_database` has no server input | P03.S03 |
| EXE-005 | Backup and restore honor the server | DC | ❌ | `server_id` is "reserved" in `core/crates/oxploy-api/src/routers/backup.rs` | P03.S03 |
| EXE-006 | Docker tools take a server | DC | ❌ | `core/crates/oxploy-api/src/routers/docker.rs` only uses `state.docker` | P03.S04 |
| EXE-007 | Logs and stats streams honor the server | DC | ❌ | `core/crates/oxploy-api/src/ws.rs:469` streams from the local client | P03.S04 |
| EXE-008 | Container terminal honors the server | DC | 🟡 | Host terminal uses SSH; container exec is local | P03.S04 |
| EXE-009 | Proxy config written to the owning server | DC | ❌ | `core/crates/oxploy-api/src/routers/proxy_sync.rs:32` writes local files only | P03.S05 |
| EXE-010 | Remote schedules | DC | ✅ | `core/crates/oxploy-jobs/src/scheduler.rs:715` uses `RemoteExecutor` | — |
| EXE-011 | Remote build servers | DC | 🟡 | `core/crates/oxploy-jobs/src/deploy.rs:1703` handles Docker builds; the image must still reach the target node | P03.S06 |
| EXE-012 | Server validate checks the actual server | DC | ❌ | For a remote server `validate` only opens a TCP connection to its SSH port and answers `valid: false` with `docker: null`: on the Docker test bed (software-emulated VM), a healthy node B got `{"ssh":true,"docker":null,"valid":false}` (`two_node_smoke`, P01.S04). For the local one it pings the daemon (`core/crates/oxploy-api/src/routers/server.rs:292`) | P03.S01 |
| EXE-013 | SSH connection reuse | C | ❌ | Each call reconnects; Coolify multiplexes | P03.S07 |
| EXE-014 | Jump server support | C | ❌ | Coolify `is_jump_server` | P03.S07 |
| EXE-015 | SSH host key verification | O | ✅ | Trust on first use: `core/crates/oxploy-jobs/src/deploy.rs:1723` | — |
| EXE-016 | Lint that forbids bypassing `ServerContext` | O | ❌ | Nothing stops a new `state.docker` call | P03.S08 |
| EXE-017 | Remote registry login | DC | 🟡 | Login only happens on the local path: `core/crates/oxploy-jobs/src/build.rs:108` | P03.S06 |
| EXE-018 | Copy a volume or path between servers | C | ❌ | Coolify `VolumeCloneJob`, `HostPathCloneJob`, `CloneVolumeDataWithSourceStopped` | P03.S09 |
| EXE-019 | A key stored by its public half can log in | D | ❌ | `POST /ssh-keys` takes `public_key` only and stores an empty private key (`core/crates/oxploy-api/src/routers/ssh_key.rs:135`), where upstream's `apiCreateSshKey` takes `privateKey` (`ref/dokploy/packages/server/src/db/schema/ssh-key.ts`). A server given such a key has no private half to log in with; only `POST /ssh-keys/generate` makes a key that can. On the docker test bed (software-emulated vm) (`two_node_smoke`, P01.S04): the key was stored with 200 and a server row was given it, and `GET /servers/{id}/prerequisites` answered 500. That is EXE-020's answer for every stored key today, so this cause is read in the code and not isolated in a run | P03.S01 |
| EXE-020 | A stored key's private half is decrypted before it is used | O | ❌ | `generate_ssh_key` encrypts the private key at rest (`core/crates/oxploy-api/src/routers/ssh_key.rs:197`), and every reader hands the column over as it is stored: `core/crates/oxploy-api/src/routers/server.rs:630`, `core/crates/oxploy-api/src/routers/server.rs:782`, `core/crates/oxploy-api/src/routers/server.rs:826`, `core/crates/oxploy-jobs/src/deploy.rs:1727` and `core/crates/oxploy-jobs/src/scheduler.rs:1062`. Nothing calls `decrypt_value` for it, so with a data key set no remote or build server can be reached over SSH. On the docker test bed (software-emulated vm) (`two_node_smoke`, P01.S04): the server generated a key, its public half was put into node B's `authorized_keys`, and `GET /servers/{id}/prerequisites` answered 500; the stored private half began with `enc:`, the mark of an encrypted value, and no host key of node B was ever trusted, so no connection was made. That the encrypted value is what `decode_secret_key` refuses (`core/crates/oxploy-infra/src/ssh/client.rs:288`) is read in the code, not isolated in a run | P03.S01 |

## Steps

### P03.S01 — `ServerContext`
- **Features:** EXE-001, EXE-012, EXE-019, EXE-020
- **Depends on:** P01.S04, P02.S01
- **Files:** `core/crates/oxploy-infra/src/process.rs`, `core/crates/oxploy-infra/src/docker/client.rs`
- **Do:** Add `ServerContext` holding a `DockerClient`, a `ProcessExecutor` and a file API (local filesystem or SFTP), per [D-05](../decisions.md#locked-decisions). `ServerContext::resolve(db, server_id)` returns local when the id is empty or `local`, otherwise opens SSH with the server's key. A resource pointing at a missing server returns an error, and never falls back to local. Rewrite `validate` to use it and to run real checks through the executor. Two defects keep a stored key from opening SSH today. The private key is encrypted at rest and read back as stored (EXE-020): decrypt it where the key is loaded, once, for every caller. A key stored through `POST /ssh-keys` has no private half (EXE-019): take it there, encrypted, as upstream's input does, and never answer success for a key that cannot work. `two_node_smoke` reports all three as known bugs of this step, and each becomes a real check when it is gone.
- **Acceptance:** Validate reports failure for a stopped remote and success for a healthy one. A missing server id returns an error. Unit tests cover the fallback rule.
- **Verify:** `just e2e two_node_validate`
- **Size:** M

### P03.S02 — Deploys run on the right server
- **Features:** EXE-002, EXE-003
- **Depends on:** P03.S01
- **Files:** `core/crates/oxploy-jobs/src/deploy.rs`
- **Do:** `run_application_deploy`, `run_compose_deploy` and `run_preview_deploy` resolve `ServerContext` from the job instead of receiving a client. Git clone and build run on the target or build server. For remote compose, transfer files by SFTP and run `docker compose` or `docker stack` through the executor.
- **Acceptance:** A service with `server_id = B` exists on B and not on A. A deploy to an unreachable server fails with a clear message, and creates nothing locally. Cancelling a remote deploy stops the remote build.
- **Verify:** `just e2e two_node_app_deploy two_node_compose_deploy`
- **Size:** L

### P03.S03 — Databases and backups run on the right server
- **Features:** EXE-004, EXE-005
- **Depends on:** P03.S01
- **Files:** `core/crates/oxploy-jobs/src/backup.rs`, `core/crates/oxploy-jobs/src/restore.rs`
- **Do:** Route the six DB routers and their shared helpers through `ServerContext`. Backups run `pg_dump` and friends on the DB's server, and stream the result from there to S3 without buffering the whole dump on the Oxploy host. Restore mirrors this.
- **Acceptance:** A Postgres DB on node B can be created, stopped, backed up and restored, with all containers on B.
- **Verify:** `just e2e two_node_db two_node_backup_restore`
- **Size:** L

### P03.S04 — Tools and streams take a server
- **Features:** EXE-006, EXE-007, EXE-008
- **Depends on:** P03.S01
- **Do:** Docker routes accept `server_id`. WS log, stats and exec endpoints resolve the container's server. Keep one SSH tunnel per WS connection and close it when the socket closes.
- **Acceptance:** Logs, stats and a container shell all work for a container on node B. Closing the socket frees the tunnel.
- **Verify:** `just e2e two_node_streams`
- **Size:** M

### P03.S05 — Proxy config on the owning server
- **Features:** EXE-009
- **Depends on:** P03.S01
- **Files:** `core/crates/oxploy-api/src/routers/proxy_sync.rs`
- **Do:** Proxy sync writes through the server's file API, using a temp file and rename so the proxy never reads a partial file. Each server runs its own proxy. Domain changes for a remote app update only that server.
- **Acceptance:** A domain on node B's app answers through B's proxy, and A's config has no entry for it.
- **Verify:** `just e2e two_node_domain`
- **Size:** M

### P03.S06 — Build server delivery and registry login
- **Features:** EXE-011, EXE-017
- **Depends on:** P03.S02
- **Do:** When build and target servers differ, push to the configured registry and pull on the target. Fail at save time if no registry is set. Run `docker login` on whichever server does the push or pull.
- **Acceptance:** Build on node A, run on node B, using a local registry container.
- **Verify:** `just e2e two_node_build_server`
- **Size:** M

### P03.S07 — SSH reuse and jump hosts
- **Features:** EXE-013, EXE-014
- **Depends on:** P03.S01
- **Refs:** `ref/coolify/app/Jobs/CleanupStaleMultiplexedConnections.php`
- **Do:** Keep a per-server connection pool with idle expiry. Add a `jump_server_id` to the server model, and open connections through it with `russh`. Evict and reconnect after a failed health check.
- **Acceptance:** 100 sequential commands open one connection. A server behind a jump host deploys successfully, in a three-container E2E.
- **Verify:** `just e2e ssh_pool jump_host`
- **Size:** M

### P03.S08 — Enforce it
- **Features:** EXE-016
- **Depends on:** P03.S02, P03.S03, P03.S04
- **Do:** Remove `docker` from `AppState`, except for the small local-only setup path. The compiler then enforces the rule, which is stronger than a lint.
- **Acceptance:** `state.docker` no longer compiles in a router.
- **Verify:** `grep -rn 'state\.docker' core/crates/oxploy-api/src/routers` prints nothing.
- **Size:** S

### P03.S09 — Volume copy primitive
- **Features:** EXE-018
- **Depends on:** P03.S03
- **Refs:** `ref/coolify/app/Jobs/VolumeCloneJob.php`, `ref/coolify/app/Jobs/HostPathCloneJob.php`, `ref/coolify/app/Actions/Shared/CloneVolumeDataWithSourceStopped.php`
- **Do:** Build a tested primitive that copies a named volume or host path between servers by streaming `tar` over SSH, with a checksum afterwards. P05.S09 and P11.S09 use it.
- **Acceptance:** A 1 GB volume copies across nodes and the checksums match. An interrupted copy leaves the source untouched and reports failure.
- **Verify:** `just e2e two_node_volume_copy`
- **Size:** M
