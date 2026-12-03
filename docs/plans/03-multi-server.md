# P03 — Multi-server execution

**Depends on:** P00, P01, P02

**Goal:** every operation runs on the server the resource belongs to.

**Why this is urgent:** selecting a remote server does not deploy there today. The deploy handler passes the local client (`core/crates/oxploy-api/src/routers/application.rs:633`), and `server_id` only feeds the lock and concurrency counters (`core/crates/oxploy-jobs/src/deploy.rs:267`). The app lands on the Oxploy host with no error, which the smoke script of P00.S09 demonstrated and `just e2e smoke` still reports as its known bug `remote server routing` (P03.S02). Routers use `state.docker` 124 times; `connect_via_ssh` has one caller, for build servers (`core/crates/oxploy-jobs/src/deploy.rs:1739`).

**Done means:** a two-node E2E proves each resource type lands on, and is operated on, the correct node.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| EXE-001 | One `ServerContext` for Docker, shell and files | O | 🟡 | Implemented on 2026-12-02 in the commit of P03.S01: `ServerContext` (`core/crates/oxploy-infra/src/server/context.rs`) holds `DockerClient`, `ServerExecutor` (`ProcessExecutor`), and `ServerFiles` (`FileApi` over local fs or SFTP), with `ServerContext::resolve(db, server_id)` returning local only for empty/`local` and opening SSH plus a `direct-streamlocal` Docker tunnel otherwise without falling back to local. Not yet verified: that is the final pass (D-21). | P03.S01 |
| EXE-002 | Application deploy honors its server | DC | 🟡 | Implemented on 2026-12-02 in the commit of P03.S02: `run_application_deploy` and `run_preview_deploy` (`core/crates/oxploy-jobs/src/deploy.rs`) now resolve `ServerContext::resolve(db, server_id)` instead of taking a local `DockerClient`, targeting the server's Docker daemon (and build server's `ServerContext` when configured) and writing file mounts through `ServerFiles`. Not yet verified: that is the final pass (D-21). | P03.S02 |
| EXE-003 | Compose deploy honors its server | DC | 🟡 | Implemented on 2026-12-02 in the commit of P03.S02: `run_compose_deploy` (`core/crates/oxploy-jobs/src/deploy.rs`) now resolves `ServerContext::resolve(db, server_id)`, syncs the prepared compose directory to remote servers over SFTP (`ServerFiles`), and executes `docker compose`/`docker stack` and Traefik network attachment through `ServerExecutor`. Not yet verified: that is the final pass (D-21). | P03.S02 |
| EXE-004 | Database lifecycle honors its server | DC | 🟡 | Implemented on 2026-12-02 in the commit of P03.S03: all six DB routers (`postgres`, `mysql`, `mariadb`, `mongo`, `redis`, `libsql`), `remove_engine_container`, and `run_database_deploy` (`core/crates/oxploy-jobs/src/db_deploy.rs`) now resolve `ServerContext::resolve` for the database's `server_id`, and all six DB create requests accept `server_id`. Not yet verified: that is the final pass (D-21). | P03.S03 |
| EXE-005 | Backup and restore honor the server | DC | 🟡 | Implemented on 2026-12-02 in the commit of P03.S03: `run_backup`, `run_restore`, `run_volume_restore`, `run_webserver_restore`, the worker, and `core/crates/oxploy-api/src/routers/backup.rs` now resolve `ServerContext` from the owning service's `server_id` and stream dumps/archives directly between the target server and S3 (`S3StreamUploader`/`S3ObjectStream`) without buffering the whole dump on the Oxploy host. Not yet verified: that is the final pass (D-21). | P03.S03 |
| EXE-006 | Docker tools take a server | DC | 🟡 | Implemented on 2026-12-02 in the commit of P03.S04: all Docker tool routes in `core/crates/oxploy-api/src/routers/docker.rs` and `core/crates/oxploy-api/src/routers/docker_image.rs` now accept `server_id`, resolve `ServerContext::resolve`, and close the tunnel afterwards (with `get_volume_size` using `ServerExecutor` on remote hosts). Not yet verified: that is the final pass (D-21). | P03.S04 |
| EXE-007 | Logs and stats streams honor the server | DC | 🟡 | Implemented on 2026-12-02 in the commit of P03.S04: `/ws/docker-container-logs/{id}` and `/ws/listen-docker-stats-monitoring/{id}` (`core/crates/oxploy-api/src/ws.rs`) resolve the container's server (explicit `server_id`, managed resource lookup, or server probe), keep one SSH tunnel per WS connection, and close the tunnel via `TunnelGuard`/`ServerContext::close` when the socket closes. Not yet verified: that is the final pass (D-21). | P03.S04 |
| EXE-008 | Container terminal honors the server | DC | 🟡 | Implemented on 2026-12-02 in the commit of P03.S04: `/ws/docker-container-terminal/{id}` and `/ws/terminal?container_id=...` (`core/crates/oxploy-api/src/ws.rs`) resolve the container's `ServerContext`, relay exec TTY over the server's single SSH tunnel, and close the tunnel and SSH session when the socket closes. Not yet verified: that is the final pass (D-21). | P03.S04 |
| EXE-009 | Proxy config written to the owning server | DC | 🟡 | Implemented on 2026-12-03 in the commit of P03.S05: `ServerContext::write_file_atomic` (`core/crates/oxploy-infra/src/server/context.rs`) writes via temp file and atomic rename through `ServerFiles`, and `proxy_sync.rs` plus `deploy.rs` (`generate_traefik_config`, `generate_preview_traefik_config`) now write and remove Traefik dynamic configs and custom certificates on the owning server's `ServerContext`. Not yet verified: that is the final pass (D-21). | P03.S05 |
| EXE-010 | Remote schedules | DC | ✅ | `core/crates/oxploy-jobs/src/scheduler.rs:715` uses `RemoteExecutor` | — |
| EXE-011 | Remote build servers | DC | 🟡 | Implemented on 2026-12-03 in the commit of P03.S06: `create_application`/`update_application` (`core/crates/oxploy-api/src/routers/application.rs`) expose `build_server_id`/`registry_id`/`build_registry_id` and fail at save time (422) when build and target servers differ without a registry, and `run_application_deploy` (`core/crates/oxploy-jobs/src/deploy.rs`) tags with the normalized registry URL/prefix, pushes from the build server, pulls onto the target server, and passes registry credentials to Swarm. Not yet verified: that is the final pass (D-21). | P03.S06 |
| EXE-012 | Server validate checks the actual server | DC | 🟡 | Implemented on 2026-12-02 in the commit of P03.S01: `validate_server` (`core/crates/oxploy-api/src/routers/server.rs`) resolves `ServerContext` for the server and runs `docker info --format '{{.ServerVersion}}'` through its `ProcessExecutor`, returning `ssh`/`docker`/`valid` booleans from the real check. Not yet verified: that is the final pass (D-21). | P03.S01 |
| EXE-013 | SSH connection reuse | C | 🟡 | Implemented on 2026-12-03 in the commit of P03.S07: `SshPool` (`core/crates/oxploy-infra/src/ssh/pool.rs`) maintains per-server pooled `russh` connections with idle expiry (`OXPLOY_SSH_POOL_IDLE_SECS`, default 300s), active `keepalive@openssh.com` health checks with automatic eviction and reconnect, background reaping and graceful shutdown in `serve.rs`, and reuse across `ServerContext::resolve`, server/cluster/WS routers, and remote schedules. Not yet verified: that is the final pass (D-21). | P03.S07 |
| EXE-014 | Jump server support | C | 🟡 | Implemented on 2026-12-03 in the commit of P03.S07: forward migration `m20261203_000001_add_server_jump_server_id` and `server::Model` add nullable `jump_server_id` (validated for existence, non-local, cycle-freedom, and max hop depth on create/update and guarded on delete in `routers/server.rs`), and `SshPool::acquire_for_server`/`SshClient::connect_with_key_memory_via_jump` tunnel multi-hop SSH connections via `russh` `direct-tcpip` + `client::connect_stream`. Not yet verified: that is the final pass (D-21). | P03.S07 |
| EXE-015 | SSH host key verification | O | ✅ | Trust on first use: `core/crates/oxploy-jobs/src/deploy.rs:1723` | — |
| EXE-016 | Lint that forbids bypassing `ServerContext` | O | 🟡 | Implemented on 2026-12-03 in the commit of P03.S08: removed `pub docker: DockerClient` from `AppState` (`core/crates/oxploy-api/src/state.rs`) and routed all remaining routers (`application`, `compose`, `preview_deployment`, `proxy_sync`, `cluster`, `swarm`, `network`, `server`, `settings`) through `AppState::resolve_server` / `ServerContext`, keeping direct local `DockerClient` creation only in the CLI setup/boot path (`oxploy-cli`). Not yet verified: that is the final pass (D-21). | P03.S08 |
| EXE-017 | Remote registry login | DC | 🟡 | Implemented on 2026-12-03 in the commit of P03.S06: `ServerContext::docker_login`/`docker_logout`/`docker_push`/`docker_pull` (`core/crates/oxploy-infra/src/server/context.rs`) run `docker --config <tmp> login --password-stdin` over local CLI or remote SSH stdin on whichever server pushes or pulls, decrypting stored registry passwords in `deploy.rs`, normalizing registry hosts in `build.rs`, and routing `POST /registry/{id}/test-connection` through `ServerContext`. Not yet verified: that is the final pass (D-21). | P03.S06 |
| EXE-018 | Copy a volume or path between servers | C | 🟡 | Implemented on 2026-12-03 in the commit of P03.S09: `copy_volume_or_path` and `compute_tree_checksum` (`core/crates/oxploy-infra/src/server/volume_copy.rs`) stream `tar` between local or remote `ServerContext` instances over a bounded 64 KiB duplex pipe (mounting source volumes read-only so interruptions leave the source untouched) and verify a deterministic SHA-256 tree checksum afterwards. Not yet verified: that is the final pass (D-21). | P03.S09 |
| EXE-019 | A key stored by its public half can log in | D | 🟡 | Implemented on 2026-12-02 in the commit of P03.S01: `POST /ssh-keys` (`core/crates/oxploy-api/src/routers/ssh_key.rs`) now requires `private_key`, validates it with `SshClient::validate_private_key` (rejecting unusable keys with 400 and deriving `public_key` when omitted), and encrypts it before storage. Not yet verified: that is the final pass (D-21). | P03.S01 |
| EXE-020 | A stored key's private half is decrypted before it is used | O | 🟡 | Implemented on 2026-12-02 in the commit of P03.S01: `find_ssh_key_by_id` (`core/crates/oxploy-infra/src/db/services/infra.rs`) decrypts `enc:`-prefixed `private_key` values using `OXPLOY_DATA_KEY` once at load time for every caller. Not yet verified: that is the final pass (D-21). | P03.S01 |

## Steps

### P03.S01 — `ServerContext`
- **Features:** EXE-001, EXE-012, EXE-019, EXE-020
- **Depends on:** P01.S04, P02.S01
- **Files:** `core/crates/oxploy-infra/src/process.rs`, `core/crates/oxploy-infra/src/docker/client.rs`
- **Do:** Add `ServerContext` holding a `DockerClient`, a `ProcessExecutor` and a file API (local filesystem or SFTP), per [D-05](../decisions.md#locked-decisions). `ServerContext::resolve(db, server_id)` returns local when the id is empty or `local`, otherwise opens SSH with the server's key. A resource pointing at a missing server returns an error, and never falls back to local. Rewrite `validate` to use it and to run real checks through the executor. Two defects keep a stored key from opening SSH today. The private key is encrypted at rest and read back as stored (EXE-020): decrypt it where the key is loaded, once, for every caller. A key stored through `POST /ssh-keys` has no private half (EXE-019): take it there, encrypted, as upstream's input does, and never answer success for a key that cannot work. `two_node_smoke` reports all three as known bugs of this step, and each becomes a real check when it is gone.
- **Acceptance:** Validate reports failure for a stopped remote and success for a healthy one. A missing server id returns an error. Unit tests cover the fallback rule.
- **Verify:** `just e2e two_node_validate`
- **Size:** M
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e two_node_validate` and `just e2e two_node_smoke`, that `validate` reports success for a healthy remote node and failure for a stopped one, that `ServerContext::resolve` errors on a missing server id without falling back to local, that `POST /ssh-keys` stores a working encrypted private key and rejects invalid ones, and that `find_ssh_key_by_id` decrypts stored keys for every SSH caller.

### P03.S02 — Deploys run on the right server
- **Features:** EXE-002, EXE-003
- **Depends on:** P03.S01
- **Files:** `core/crates/oxploy-jobs/src/deploy.rs`
- **Do:** `run_application_deploy`, `run_compose_deploy` and `run_preview_deploy` resolve `ServerContext` from the job instead of receiving a client. Git clone and build run on the target or build server. For remote compose, transfer files by SFTP and run `docker compose` or `docker stack` through the executor.
- **Acceptance:** A service with `server_id = B` exists on B and not on A. A deploy to an unreachable server fails with a clear message, and creates nothing locally. Cancelling a remote deploy stops the remote build.
- **Verify:** `just e2e two_node_app_deploy two_node_compose_deploy`
- **Size:** L
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e two_node_app_deploy two_node_compose_deploy`, that an app or compose service with `server_id = B` lands on B and not on A, that deploying to an unreachable server fails cleanly without creating anything locally, and that cancelling a remote deploy stops the remote build.

### P03.S03 — Databases and backups run on the right server
- **Features:** EXE-004, EXE-005
- **Depends on:** P03.S01
- **Files:** `core/crates/oxploy-jobs/src/backup.rs`, `core/crates/oxploy-jobs/src/restore.rs`
- **Do:** Route the six DB routers and their shared helpers through `ServerContext`. Backups run `pg_dump` and friends on the DB's server, and stream the result from there to S3 without buffering the whole dump on the Oxploy host. Restore mirrors this.
- **Acceptance:** A Postgres DB on node B can be created, stopped, backed up and restored, with all containers on B.
- **Verify:** `just e2e two_node_db two_node_backup_restore`
- **Size:** L
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e two_node_db two_node_backup_restore`, that a Postgres DB created with `server_id = B` deploys, stops, starts, backs up, and restores entirely on node B with zero containers on node A and without buffering full dumps on the Oxploy host.

### P03.S04 — Tools and streams take a server
- **Features:** EXE-006, EXE-007, EXE-008
- **Depends on:** P03.S01
- **Do:** Docker routes accept `server_id`. WS log, stats and exec endpoints resolve the container's server. Keep one SSH tunnel per WS connection and close it when the socket closes.
- **Acceptance:** Logs, stats and a container shell all work for a container on node B. Closing the socket frees the tunnel.
- **Verify:** `just e2e two_node_streams`
- **Size:** M
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e two_node_streams`, that Docker tool endpoints accept `server_id` for node B, that WS container logs, stats, and interactive container exec resolve and stream from a container on node B, and that closing each WebSocket closes and frees its SSH tunnel and local listener port.

### P03.S05 — Proxy config on the owning server
- **Features:** EXE-009
- **Depends on:** P03.S01
- **Files:** `core/crates/oxploy-api/src/routers/proxy_sync.rs`
- **Do:** Proxy sync writes through the server's file API, using a temp file and rename so the proxy never reads a partial file. Each server runs its own proxy. Domain changes for a remote app update only that server.
- **Acceptance:** A domain on node B's app answers through B's proxy, and A's config has no entry for it.
- **Verify:** `just e2e two_node_domain`
- **Size:** M
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first, with `just e2e two_node_domain`, that a domain on node B's app is written atomically to node B's Traefik dynamic config and answered through B's proxy while node A's config has no entry for it.

### P03.S06 — Build server delivery and registry login
- **Features:** EXE-011, EXE-017
- **Depends on:** P03.S02
- **Do:** When build and target servers differ, push to the configured registry and pull on the target. Fail at save time if no registry is set. Run `docker login` on whichever server does the push or pull.
- **Acceptance:** Build on node A, run on node B, using a local registry container.
- **Verify:** `just e2e two_node_build_server`
- **Size:** M
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first, with `just e2e two_node_build_server`, that saving an app with differing `build_server_id` and `server_id` fails with 422 without a registry, that building on node A pushes to the local registry container and pulls onto node B with `docker login --password-stdin` executing on whichever server pushes or pulls (and cleaning up its temp config dir afterwards), and that encrypted registry passwords decrypt cleanly on deploy.

### P03.S07 — SSH reuse and jump hosts
- **Features:** EXE-013, EXE-014
- **Depends on:** P03.S01
- **Refs:** `ref/coolify/app/Jobs/CleanupStaleMultiplexedConnections.php`
- **Do:** Keep a per-server connection pool with idle expiry. Add a `jump_server_id` to the server model, and open connections through it with `russh`. Evict and reconnect after a failed health check.
- **Acceptance:** 100 sequential commands open one connection. A server behind a jump host deploys successfully, in a three-container E2E.
- **Verify:** `just e2e ssh_pool jump_host`
- **Size:** M
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first, with `just e2e ssh_pool jump_host` and targeted pool tests, that 100 sequential commands reuse one pooled SSH connection, that idle connections expire and dead connections are evicted and reconnected after a failed `health_check`, and that deploying to a server behind a `jump_server_id` succeeds end-to-end in a three-container E2E.

### P03.S08 — Enforce it
- **Features:** EXE-016
- **Depends on:** P03.S02, P03.S03, P03.S04
- **Do:** Remove `docker` from `AppState`, except for the small local-only setup path. The compiler then enforces the rule, which is stronger than a lint.
- **Acceptance:** `state.docker` no longer compiles in a router.
- **Verify:** `grep -rn 'state\.docker' core/crates/oxploy-api/src/routers` prints nothing.
- **Size:** S
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first, with `grep -rn 'state\.docker' core/crates/oxploy-api/src/routers` and `api_project_tests`, that `state.docker` does not compile in any router, that `application`/`compose`/`preview_deployment`/`network`/`cluster`/`swarm`/`server`/`settings` route Docker operations through `ServerContext` for the owning or queried `server_id`, and that the stand-in daemon tests in `api_project_tests.rs` pass through `AppState::set_local_docker`.

### P03.S09 — Volume copy primitive
- **Features:** EXE-018
- **Depends on:** P03.S03
- **Refs:** `ref/coolify/app/Jobs/VolumeCloneJob.php`, `ref/coolify/app/Jobs/HostPathCloneJob.php`, `ref/coolify/app/Actions/Shared/CloneVolumeDataWithSourceStopped.php`
- **Do:** Build a tested primitive that copies a named volume or host path between servers by streaming `tar` over SSH, with a checksum afterwards. P05.S09 and P11.S09 use it.
- **Acceptance:** A 1 GB volume copies across nodes and the checksums match. An interrupted copy leaves the source untouched and reports failure.
- **Verify:** `just e2e two_node_volume_copy`
- **Size:** M
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first, with `just e2e two_node_volume_copy`, that a 1 GB named volume and a host path copy across nodes with matching SHA-256 tree checksums and O(1) host memory, and that an interrupted copy leaves the source untouched and reports failure.
