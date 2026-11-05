# P07 — Databases

**Depends on:** P00, P01, P02, P03, P04, P09

**Goal:** every engine from both projects, with the same lifecycle.

**Done means:** one parametrized E2E covers create, write, redeploy, confirm data, change password and delete, for all ten engines, on both runtime targets.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| DBS-001 | PostgreSQL | DC | ✅ | `core/crates/oxploy-api/src/routers/postgres.rs`; live: data survives rebuild and restart | — |
| DBS-002 | MySQL | DC | ✅ | `core/crates/oxploy-api/src/routers/mysql.rs` | — |
| DBS-003 | MariaDB | DC | ✅ | `core/crates/oxploy-api/src/routers/mariadb.rs` | — |
| DBS-004 | MongoDB | DC | ✅ | `core/crates/oxploy-api/src/routers/mongo.rs` | — |
| DBS-005 | Redis | DC | 🟡 | `core/crates/oxploy-api/src/routers/redis.rs`; starts with no password until REP-020 is fixed | P07.S01 |
| DBS-006 | LibSQL | D | ✅ | `core/crates/oxploy-api/src/routers/libsql.rs` | — |
| DBS-007 | LibSQL replicas | D | 🟡 | Columns exist; replica wiring unproven | P07.S01 |
| DBS-008 | KeyDB | C | ❌ | Not an engine here | P07.S02 |
| DBS-009 | Dragonfly | C | ❌ | Not an engine here | P07.S02 |
| DBS-010 | ClickHouse | C | ❌ | Not an engine here | P07.S02 |
| DBS-011 | SQLite as a managed resource | C | ❌ | Coolify `StartSqlite` | P07.S02 |
| DBS-012 | Start, stop, reload, rebuild, deploy with logs | DC | ✅ | Shared route set on all six engine routers | — |
| DBS-013 | Change password | D | ✅ | `POST /postgres/{id}/change-password`, shell-quoted | — |
| DBS-014 | Data volume persistence | DC | ✅ | Named volume bound at `core/crates/oxploy-api/src/routers/postgres.rs:230`; live | — |
| DBS-015 | External port | DC | ✅ | `POST /postgres/{id}/save-connection` | — |
| DBS-016 | Update settings, image, resources | DC | 🟡 | `POST /postgres/{id}/update` saves; limits are not applied to the service | P04.S01 |
| DBS-017 | Custom args and env | D | ✅ | `args` and `env` columns | — |
| DBS-018 | Move between environments | DC | ✅ | `POST /postgres/{id}/move` | — |
| DBS-019 | Logs with search | DC | ✅ | `GET /postgres/{id}/logs` | — |
| DBS-020 | TLS with a managed CA | C | ❌ | Coolify `enable_ssl`, `ssl_mode`, `RegenerateSslCertJob` | P07.S03 |
| DBS-021 | Custom engine config | C | ❌ | Coolify `postgres_conf`, `mysql_conf`, `redis_conf` | P07.S04 |
| DBS-022 | Init scripts | C | ❌ | Coolify `init_scripts` | P07.S04 |
| DBS-023 | Import a dump | C | ❌ | Coolify `StartDatabaseImport` and `/databases/{uuid}/imports` | P07.S05 |
| DBS-024 | Clone a database | C | ❌ | Coolify `/databases/{uuid}/clone` | P05.S09 |
| DBS-025 | Flush | C | ❌ | Coolify `FlushDatabase` for Redis-family engines | P07.S04 |
| DBS-026 | Health status | C | ❌ | No health check on DB services | P07.S01 |

## Steps

### P07.S01 — Prove the current engines
- **Features:** DBS-005, DBS-007, DBS-026
- **Depends on:** P04.S02
- **Refs:** `ref/dokploy/packages/server/src/utils/databases/libsql.ts`
- **Do:** Databases run as plain containers today, even on Swarm; [D-07](../decisions.md#locked-decisions) keeps that for now. Write the parametrized scenario and run it for all six engines. It will find bugs, and fixing them belongs to this step. Add an engine-appropriate health check to each. Wire LibSQL's primary and replica mode, with its gRPC and admin ports.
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
- **Features:** DBS-021, DBS-022, DBS-025
- **Depends on:** P07.S02
- **Do:** Add a custom config field, mounted as a file and validated where the engine offers a check command. Init scripts mount into the engine's init directory and run on first boot only, which the UI must say. Flush requires an explicit confirm.
- **Acceptance:** A custom `max_connections` shows up in `SHOW`. An init script creates a table once. A flush empties Redis.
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
