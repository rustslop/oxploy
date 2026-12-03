# P07 — Databases

**Depends on:** P00, P01, P02, P03, P04, P09

**Goal:** every engine from both projects, with the same lifecycle.

**Done means:** one parametrized E2E covers create, write, redeploy, confirm data, change password and delete, for all ten engines, on both runtime targets.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| DBS-001 | PostgreSQL | DC | ✅ | `core/crates/oxploy-api/src/routers/postgres.rs`; live: data survives rebuild and restart | — |
| DBS-002 | MySQL | DC | ✅ | `core/crates/oxploy-api/src/routers/mysql.rs`; live: refuses a wrong password, and root with no password | — |
| DBS-003 | MariaDB | DC | ✅ | `core/crates/oxploy-api/src/routers/mariadb.rs`; live: refuses a wrong password, and root with no password | — |
| DBS-004 | MongoDB | DC | ✅ | `core/crates/oxploy-api/src/routers/mongo.rs`; live: refuses a client with no password | — |
| DBS-005 | Redis | DC | ✅ | `core/crates/oxploy-api/src/routers/redis.rs`; live: refuses a client with no password, and a password change applies to the running server | — |
| DBS-006 | LibSQL | D | ✅ | `core/crates/oxploy-api/src/routers/libsql.rs`; live: refuses a client with no credentials | — |
| DBS-007 | LibSQL replicas | D | 🟡 | Columns exist; replica wiring unproven | P07.S01 |
| DBS-008 | KeyDB | C | ❌ | Not an engine here | P07.S02 |
| DBS-009 | Dragonfly | C | ❌ | Not an engine here | P07.S02 |
| DBS-010 | ClickHouse | C | ❌ | Not an engine here | P07.S02 |
| DBS-011 | SQLite as a managed resource | C | ❌ | Coolify `StartSqlite` | P07.S02 |
| DBS-012 | Start, stop, reload, rebuild, deploy with logs | DC | ✅ | Shared route set on all six engine routers | — |
| DBS-013 | Change password | D | ✅ | `POST /postgres/{id}/change-password`, shell-quoted | — |
| DBS-014 | Data volume persistence | DC | ✅ | Named volume bound at `core/crates/oxploy-api/src/routers/postgres.rs:231`; live | — |
| DBS-015 | External port | DC | ✅ | `POST /postgres/{id}/save-connection` | — |
| DBS-016 | Update settings, image, resources | DC | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: all six database update handlers validate CPU/memory limits with 422 and return them in responses, and `db_deploy.rs` applies `nano_cpus`, `memory`, and `memory_reservation` via `DockerClient::create_and_start_configured`. Not yet verified: that is the final pass (D-21). | P04.S01 |
| DBS-017 | Custom args and env | D | 🟡 | `env` is applied. `command` and `args` are stored and ignored at deploy, except Redis `args`: every engine starts with an empty command in its router, such as `core/crates/oxploy-api/src/routers/postgres.rs` | P07.S04 |
| DBS-018 | Move between environments | DC | ✅ | `POST /postgres/{id}/move` | — |
| DBS-019 | Logs with search | DC | ✅ | `GET /postgres/{id}/logs` | — |
| DBS-020 | TLS with a managed CA | C | ❌ | Coolify `enable_ssl`, `ssl_mode`, `RegenerateSslCertJob` | P07.S03 |
| DBS-021 | Custom engine config | C | ❌ | Coolify `postgres_conf`, `mysql_conf`, `redis_conf` | P07.S04 |
| DBS-022 | Init scripts | C | ❌ | Coolify `init_scripts` | P07.S04 |
| DBS-023 | Import a dump | C | ❌ | Coolify `StartDatabaseImport` and `/databases/{uuid}/imports` | P07.S05 |
| DBS-024 | Clone a database | C | 🟡 | Implemented in the commit of P05.S09 on 2026-12-03: `POST /{postgres,mysql,mariadb,mongo,redis,libsql}/{id}/clone` and `POST /transfers/clone` (`core/crates/oxploy-api/src/routers/transfer.rs`) copy database config, credentials, env and mounts (clearing conflicting external ports on the same server and rewriting named volumes). Setting `copy_volume_data` queues a `resource_transfer` job (`202`) that copies `{app_name}-data` and named volumes with SHA-256 verification (`core/crates/oxploy-jobs/src/transfer.rs`). Not yet verified: that is the final pass (D-21). | P05.S09 |
| DBS-025 | Flush | C | ❌ | Coolify `FlushDatabase` for Redis-family engines | P07.S04 |
| DBS-026 | Health status | C | ❌ | No health check on DB services, and `done` is written when the container has only started (`core/crates/oxploy-api/src/routers/mariadb.rs:247`), with no restart policy and nothing that looks at the container again. Measured on the Docker test bed (software-emulated VM) on 2026-11-24: the deploy answered after 3.5 s, and MariaDB opened its port 72.5 s after its container started, 281 s under host load. Under a disk flush storm on the same day the image's entrypoint gave up its own first start (`Unable to start server.`, exit code 1, no restart), and the row still read `done` (TST-016). On 2026-11-30 it did the same on a quiet host, in one of three runs of `just e2e smoke` on fresh VMs of the Docker test bed (software-emulated VM) (TST-005). `mariadb:11` was 11.8.10: its entrypoint starts a temporary server for a first start and asks it 31 times, a second apart, before `Unable to start server.`. In a run where it lived, with the container's log read through the inner daemon's API, that server answered 21 s after it started and port 3306 opened 69 s after the container, with a stall of 18 to 20 s inside each of the two starts of `mariadbd`. What made it slow in the run that died is not known. MongoDB's first start dies the same way: `core/crates/oxploy-api/src/routers/mongo.rs:230` writes `done` as soon as the container is started, with `mongo:7` and no restart policy. On 2026-12-02 the sweep's re-run of the P01.S14 proof ran the smoke five times on fresh VMs of the Docker test bed (software-emulated VM), and two runs failed on a first start and on nothing else (TST-020): MongoDB's exited with code 48 while it listened, its last log line `Shutting down` with `exitCode 48` in `initandlisten`, the first engine other than MariaDB seen to die, with the lines above it gone with the container; and MariaDB's gave up again on a quiet host (`[ERROR] [Entrypoint]: Unable to start server.`, exit code 1). The other three runs, one of them with the host loaded, passed with both first starts among the passes. The cause of neither death is known | P07.S01 |
| DBS-027 | Valkey | P | ❌ | `ref/pier/templates/databases/valkey.toml` | P07.S06 |
| DBS-028 | Cassandra and ScyllaDB | P | ❌ | `ref/pier/templates/databases/cassandra.toml`, `ref/pier/templates/databases/scylladb.toml` | P07.S06 |
| DBS-029 | PostGIS and TimescaleDB | P | ❌ | `ref/pier/templates/databases/postgis.toml`, `ref/pier/templates/databases/timescaledb.toml` | P07.S06 |
| DBS-030 | Logical databases and users: create, privileges, per-database restore | P | ❌ | `ref/pier/crates/pier-core/src/api/databases.rs` | P07.S07 |
| DBS-031 | Major version upgrade and data-directory repair | PT | ❌ | `ref/pier/crates/pier-core/src/api/pgdata_repair.rs`, `ref/temps/crates/temps-providers/src/postgres_upgrade_service.rs` | P07.S07 |
| DBS-033 | S3-compatible storage as a managed service | T | ❌ | `ref/temps/crates/temps-providers-s3` | P07.S06 |
| DBS-034 | Query statistics | T | ❌ | `ref/temps/crates/temps-providers/src/pg_stat_statements.rs` | P07.S07 |

## Steps

### P07.S01 — Prove the current engines
- **Features:** DBS-007, DBS-026
- **Depends on:** P04.S02
- **Refs:** `ref/dokploy/packages/server/src/utils/databases/libsql.ts`
- **Do:** Databases run as plain containers today, even on Swarm; [D-07](../decisions.md#locked-decisions) keeps that for now. Write the parametrized scenario and run it for all six engines. It will find bugs, and fixing them belongs to this step. Add an engine-appropriate health check to each. A deploy must stop reporting `done` while the engine is still starting, and must report a first start that failed. Wire LibSQL's primary and replica mode, with its gRPC and admin ports.
- **Acceptance:** All six pass. Redis rejects an unauthenticated client. A LibSQL replica serves data written on the primary.
- **Verify:** `just e2e db_lifecycle`
- **Size:** M

### P07.S02 — New engines
- **Features:** DBS-008, DBS-009, DBS-010, DBS-011
- **Depends on:** P07.S01
- **Files:** `core/crates/oxploy-infra/src/databases/types.rs`
- **Refs:** `ref/coolify/app/Actions/Database/StartKeydb.php`, `ref/coolify/app/Actions/Database/StartDragonfly.php`, `ref/coolify/app/Actions/Database/StartClickhouse.php`, `ref/coolify/app/Actions/Database/StartSqlite.php`
- **Do:** The six engine routers are about 800 near-identical lines each. Before adding four more, replace them with one generic engine router driven by an `Engine` enum describing image, volume path, env, health check and dump command. Migrate the existing six, and let the tests catch any change. Then add the new engines, with migrations and backup support where the engine has dump tools.
- **Acceptance:** `db_lifecycle` covers ten engines. The engine routers shrink by at least 3,000 lines. Existing route paths are unchanged.
- **Verify:** `just e2e db_lifecycle`
- **Size:** XL

### P07.S03 — Database TLS
- **Features:** DBS-020
- **Depends on:** P07.S02, P09.S10
- **Refs:** `ref/coolify/app/Models/SslCertificate.php`, `ref/coolify/app/Jobs/RegenerateSslCertJob.php`
- **Do:** Use a per-server CA. Issue a server certificate per database, mount it, and set the engine's TLS options and `ssl_mode`. Renew before expiry through a scheduled job. Expose the CA for download and in the connection string.
- **Acceptance:** A client with `sslmode=verify-full` connects. A client that requires TLS fails against a database with TLS off.
- **Verify:** `just e2e db_tls`
- **Size:** L

### P07.S04 — Config, init scripts and flush
- **Features:** DBS-017, DBS-021, DBS-022, DBS-025
- **Depends on:** P07.S02
- **Do:** Apply stored `command` and `args` at deploy. Add a custom config field, mounted as a file and validated where the engine offers a check command. Init scripts mount into the engine's init directory and run on first boot only, which the UI must say. Flush requires an explicit confirm.
- **Acceptance:** A stored extra arg reaches the running process. A custom `max_connections` shows up in `SHOW`. An init script creates a table once. A flush empties Redis.
- **Verify:** `just e2e db_config`
- **Size:** M

### P07.S05 — Import a dump
- **Features:** DBS-023
- **Depends on:** P07.S02, P02.S03
- **Refs:** `ref/coolify/app/Actions/Database/StartDatabaseImport.php`
- **Do:** Accept a multipart upload or an S3 path, stream it to the DB's server, and run the engine's import tool as a queued job with a live log. Set a size limit. Verify the database is empty first, or require an explicit overwrite.
- **Acceptance:** A dump from one database imports into a new one and the row counts match.
- **Verify:** `just e2e db_import`
- **Size:** M

### P07.S06 — More engines
- **Features:** DBS-027, DBS-028, DBS-029, DBS-033
- **Depends on:** P07.S02
- **Do:** Add each as an engine description on the shared code path from P07.S02, so no new router is needed. Pier's templates are AGPL, so write these from each image's own documentation.
- **Acceptance:** Each engine starts with enforced credentials, keeps its data across a rebuild, and backs up and restores.
- **Verify:** `just e2e db_engines_extra`
- **Size:** L

### P07.S07 — Database administration
- **Features:** DBS-030, DBS-031, DBS-034
- **Depends on:** P07.S01
- **Do:** Add create, list and drop for logical databases and users, with privileges and a per-database restore upload, for Postgres and MySQL-family engines. Add a Postgres major upgrade with a forced backup first. Detect a data-directory mismatch and offer repair. Show top queries from `pg_stat_statements` when enabled.
- **Acceptance:** A new user can only reach its own database. An upgrade from 15 to 16 keeps data, and a failed upgrade restores the backup. The stats page lists a test query.
- **Verify:** `just e2e db_admin db_major_upgrade`
- **Size:** L
