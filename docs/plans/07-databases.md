# P07 — Databases

**Depends on:** P00, P01, P02, P03, P04, P09

**Goal:** every engine from both projects, with the same lifecycle.

**Done means:** one parametrized E2E covers create, write, redeploy, confirm data, change password and delete, for all ten engines, on both runtime targets.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| DBS-001 | PostgreSQL | DC | ✅ | Served through `core/crates/oxploy-api/src/routers/database.rs` since P07.S02 replaced the six engine routers; live before that: data survives rebuild and restart | — |
| DBS-002 | MySQL | DC | ✅ | Served through `core/crates/oxploy-api/src/routers/database.rs` since P07.S02 replaced the six engine routers; live before that: refuses a wrong password, and root with no password | — |
| DBS-003 | MariaDB | DC | ✅ | Served through `core/crates/oxploy-api/src/routers/database.rs` since P07.S02 replaced the six engine routers; live before that: refuses a wrong password, and root with no password | — |
| DBS-004 | MongoDB | DC | ✅ | Served through `core/crates/oxploy-api/src/routers/database.rs` since P07.S02 replaced the six engine routers; live before that: refuses a client with no password | — |
| DBS-005 | Redis | DC | ✅ | Served through `core/crates/oxploy-api/src/routers/database.rs` since P07.S02 replaced the six engine routers; live before that: refuses a client with no password, and a password change applies to the running server | — |
| DBS-006 | LibSQL | D | ✅ | Served through `core/crates/oxploy-api/src/routers/database.rs` since P07.S02 replaced the six engine routers; live before that: refuses a client with no credentials | — |
| DBS-007 | LibSQL replicas | D | 🟡 | Implemented in the commit of P07.S01 on 2026-12-05: the deploy of a replica (`core/crates/oxploy-jobs/src/db_deploy.rs`) sets `SQLD_NODE=replica` with `SQLD_PRIMARY_URL`, the gRPC address of its primary from `sqld_primary_url` without which the job fails, a primary publishes `external_grpc_port` to container port 5001, and `external_admin_port` is published to 5000 with `SQLD_ADMIN_LISTEN_ADDR` set, which the image leaves unset so that no admin API starts at all (that API has no password of its own, so it starts only for a database that publishes the port). `POST /libsql` and `POST /libsql/{id}/update` refuse a replica with no primary URL and a replica with a gRPC port, which it has no listener for; `sqld` facts read in the source of `tursodatabase/libsql` (`docker-entrypoint.sh`, `libsql-server/src/main.rs`). The `db_lifecycle` scenario creates a primary with both ports and a replica of it, and reads on the replica the row written to the primary. Not yet verified: that is the final pass (D-21). | P07.S01 |
| DBS-008 | KeyDB | C | 🟡 | Implemented in the commit of P07.S02 on 2026-12-05: `GET` and `POST /{engine}` and sixteen companion routes, served by `core/crates/oxploy-api/src/routers/database.rs` from one row of `engine_database` (`core/crates/oxploy-infra/src/db/migrations/m20261205_000001_create_engine_database.rs`). The deploy (`core/crates/oxploy-jobs/src/db_deploy.rs`) starts `eqalpha/keydb:latest` as `keydb-server --requirepass` with `REDIS_PASSWORD`, a `/data` volume and `keydb-cli ping` as its health check (`Engine` in `core/crates/oxploy-infra/src/databases/types.rs`). It has no dump tool, so there is no backup of it. Not yet verified: that is the final pass (D-21). | P07.S02 |
| DBS-009 | Dragonfly | C | 🟡 | Implemented in the commit of P07.S02 on 2026-12-05: `GET` and `POST /{engine}` and sixteen companion routes, served by `core/crates/oxploy-api/src/routers/database.rs` from one row of `engine_database` (`core/crates/oxploy-infra/src/db/migrations/m20261205_000001_create_engine_database.rs`). The deploy starts `docker.dragonflydb.io/dragonflydb/dragonfly:latest` as `dragonfly --requirepass` with `REDIS_PASSWORD`, a `/data` volume and `redis-cli ping` as its health check (`Engine` in `core/crates/oxploy-infra/src/databases/types.rs`). It has no dump tool, so there is no backup of it. Not yet verified: that is the final pass (D-21). | P07.S02 |
| DBS-010 | ClickHouse | C | 🟡 | Implemented in the commit of P07.S02 on 2026-12-05: `GET` and `POST /{engine}` and sixteen companion routes, served by `core/crates/oxploy-api/src/routers/database.rs` from one row of `engine_database` (`core/crates/oxploy-infra/src/db/migrations/m20261205_000001_create_engine_database.rs`). The deploy starts `clickhouse/clickhouse-server:latest` with `CLICKHOUSE_USER`, `CLICKHOUSE_PASSWORD` and `CLICKHOUSE_DB`, a `/var/lib/clickhouse` volume, the native port 9000 published by `save-connection`, and `clickhouse-client` running `SELECT 1` as its health check (`Engine` in `core/crates/oxploy-infra/src/databases/types.rs`); a password change runs `ALTER USER` in the server, and `POST /backups/{id}/manual/clickhouse` dumps the database with `BACKUP DATABASE ... TO File(...)` into S3 (`core/crates/oxploy-jobs/src/backup.rs`), while restoring it answers 501 (BAK-026). Not yet verified: that is the final pass (D-21). | P07.S02 |
| DBS-011 | SQLite as a managed resource | C | 🟡 | Implemented in the commit of P07.S02 on 2026-12-05: `GET` and `POST /{engine}` and sixteen companion routes, served by `core/crates/oxploy-api/src/routers/database.rs` from one row of `engine_database` (`core/crates/oxploy-infra/src/db/migrations/m20261205_000001_create_engine_database.rs`). The deploy starts `peakimages/sqlite:3.54.1-v0.2.0` with `SQLITE_DATABASES`, a `/var/lib/sqlite` volume and the image's `healthcheck.sh` as its health check (`Engine` in `core/crates/oxploy-infra/src/databases/types.rs`); it is a file, so `save-connection` and `change-password` answer 400, and `POST /backups/{id}/manual/sqlite` dumps the database with `sqlite3 .dump` into S3 (`core/crates/oxploy-jobs/src/backup.rs`), while restoring it answers 501 (BAK-026). Not yet verified: that is the final pass (D-21). | P07.S02 |
| DBS-012 | Start, stop, reload, rebuild, deploy with logs | DC | ✅ | Shared route set on all six engine routers | — |
| DBS-013 | Change password | D | ✅ | `POST /postgres/{id}/change-password`, shell-quoted | — |
| DBS-014 | Data volume persistence | DC | ✅ | Named volume `{app}-data` bound to the engine's data directory by the deploy job (`core/crates/oxploy-jobs/src/db_deploy.rs`); live | — |
| DBS-015 | External port | DC | ✅ | `POST /postgres/{id}/save-connection` | — |
| DBS-016 | Update settings, image, resources | DC | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: all six database update handlers validate CPU/memory limits with 422 and return them in responses, and `db_deploy.rs` applies `nano_cpus`, `memory`, and `memory_reservation` via `DockerClient::create_and_start_configured`. Not yet verified: that is the final pass (D-21). | P04.S01 |
| DBS-017 | Custom args and env | D | 🟡 | Implemented in the commit of P07.S04 on 2026-12-05: a deploy runs the command the database stored as the image's command and no longer as its entrypoint, with `args` after what makes the server read its config file (`container_command` in `core/crates/oxploy-jobs/src/db_deploy.rs`); where none is stored the command the image declares is read from the image, so `-c max_connections=200` reaches `postgres`. A database of the Redis family that stored a command still gets `--requirepass`, and LibSQL takes no `args`. Not yet verified: that is the final pass (D-21). | P07.S04 |
| DBS-018 | Move between environments | DC | ✅ | `POST /postgres/{id}/move` | — |
| DBS-019 | Logs with search | DC | ✅ | `GET /postgres/{id}/logs` | — |
| DBS-020 | TLS with a managed CA | C | ❌ | Coolify `enable_ssl`, `ssl_mode`, `RegenerateSslCertJob` | P07.S03 |
| DBS-021 | Custom engine config | C | 🟡 | Implemented in the commit of P07.S04 on 2026-12-05: `config` on every database row (`core/crates/oxploy-infra/src/db/migrations/m20261205_000002_add_database_config_and_init_scripts.rs`), written onto the server and mounted read-only where `Engine::config` in `core/crates/oxploy-infra/src/databases/types.rs` says: Postgres, MySQL, MariaDB, MongoDB, Redis, KeyDB and ClickHouse, and refused with 422 for the others; Postgres gets `listen_addresses = '*'` when its file leaves it out. MySQL and MongoDB check the file in a one-off container before the running one is replaced (`mysqld --validate-config`, `mongod --outputConfig`); the other engines offer no check command, so their bad file fails at the start of the container, which the deploy reports. Not yet verified: that is the final pass (D-21). | P07.S04 |
| DBS-022 | Init scripts | C | 🟡 | Implemented in the commit of P07.S04 on 2026-12-05: `init_scripts`, a list of `{ filename, content }` refused unless each name is plain with an end the image runs (`check_init_scripts` in `core/crates/oxploy-infra/src/databases/types.rs`), are written under the data directory and mounted read-only at `/docker-entrypoint-initdb.d` for Postgres, MySQL, MariaDB, MongoDB and ClickHouse. The image runs them on the first start alone, and the database page of the admin SPA says so. Not yet verified: that is the final pass (D-21). | P07.S04 |
| DBS-023 | Import a dump | C | 🟡 | Implemented in the commit of P07.S05 on 2026-12-05: `POST /{engine}/{id}/import` (`import` in `core/crates/oxploy-api/src/routers/database.rs`) takes a multipart upload, staged under `imports/` of the data directory and refused past `IMPORT_MAX_BYTES` (10 GiB) as it arrives, or JSON naming a destination and an S3 key, and queues a `database_import` job (`core/crates/oxploy-jobs/src/db_import.rs`) that streams the dump through the Docker API into the engine's import tool, with what the tool prints in the deployment log while it runs. The job asks the database first what it holds and ends before it writes unless the request said `overwrite`: Postgres takes a `pg_dump` archive or plain SQL, MySQL and MariaDB a `mysqldump` file as root, MongoDB a `mongodump` archive rewritten to the row's database, LibSQL and SQLite a `.dump` file, and ClickHouse a `BACKUP` archive through `RESTORE DATABASE`, which drops every table of the target first under `overwrite`, as the SQLite family does; Redis, KeyDB and Dragonfly answer 400. Not yet verified: that is the final pass (D-21). | P07.S05 |
| DBS-024 | Clone a database | C | 🟡 | Implemented in the commit of P05.S09 on 2026-12-03: `POST /{postgres,mysql,mariadb,mongo,redis,libsql}/{id}/clone` and `POST /transfers/clone` (`core/crates/oxploy-api/src/routers/transfer.rs`) copy database config, credentials, env and mounts (clearing conflicting external ports on the same server and rewriting named volumes). Setting `copy_volume_data` queues a `resource_transfer` job (`202`) that copies `{app_name}-data` and named volumes with SHA-256 verification (`core/crates/oxploy-jobs/src/transfer.rs`). Not yet verified: that is the final pass (D-21). | P05.S09 |
| DBS-025 | Flush | C | 🟡 | Implemented in the commit of P07.S04 on 2026-12-05: `POST /{engine}/{id}/flush` runs `FLUSHALL ASYNC` in the container of a Redis, KeyDB or Dragonfly database through `REDISCLI_AUTH` (`flush` in `core/crates/oxploy-api/src/routers/database.rs`), takes the delete right, and is refused with 422 unless the body says `confirm_flush: true`; other engines answer 400. The database page asks the user to type `flush` first. Not yet verified: that is the final pass (D-21). | P07.S04 |
| DBS-026 | Health status | C | 🟡 | Implemented in the commit of P07.S01 on 2026-12-05: each database container carries a Docker health check that runs a query inside it over TCP as the engine's own user, reading the credentials from the container's environment (`health_check` in `core/crates/oxploy-jobs/src/db_deploy.rs`), and the deploy job waits for it, 600 s at most (`START_TIMEOUT`), before it writes `done`, so the status reads `running` while the engine starts. A container that stops first ends the deploy as `error` with its exit code and last log lines, and so does one still not healthy at the deadline; there is still no restart policy and nothing that looks at the container again after the deploy, which this step's Do text does not ask for. Not yet verified: that is the final pass (D-21), whose first check is that the six probes pass on the official images and that the first starts of MariaDB and MongoDB that died on the Docker test bed (exit 1 and 48; TST-016, TST-020) are reported `error` and not `done`. | P07.S01 |
| DBS-027 | Valkey | P | 🟡 | Implemented in the commit of P07.S06 on 2026-12-05: `Valkey` on the shared engine path (`Engine` in `core/crates/oxploy-infra/src/databases/types.rs`), its rows in `engine_database` (`ValkeyStore` in `core/crates/oxploy-infra/src/databases/store.rs`), and `GET` and `POST /valkey` with eighteen companion routes, import included, served by `core/crates/oxploy-api/src/routers/database.rs`. The deploy (`core/crates/oxploy-jobs/src/db_deploy.rs`) starts `valkey/valkey:8-alpine` as `valkey-server --requirepass` with `VALKEY_PASSWORD`, a `/data` volume and `valkey-cli ping` through `REDISCLI_AUTH` as its health check; a password change runs `CONFIG SET requirepass`, a confirmed flush runs `FLUSHALL ASYNC`, and it has no dump tool, as Redis has none, so there is no backup or import of it. Not yet verified: that is the final pass (D-21). | P07.S06 |
| DBS-028 | Cassandra and ScyllaDB | P | ❌ | Not started in P07.S06, which spent its time on Valkey, PostGIS, TimescaleDB and RustFS: neither official image reads a password from its environment, Cassandra's takes `authenticator` from `/etc/cassandra/cassandra.yaml`, which its entrypoint rewrites on every start, and its default role is `cassandra`/`cassandra`, so a deploy has to change that role's password once the node is up, for which the shared deploy has no step yet (`ref/pier/templates/databases/cassandra.toml`, `ref/pier/templates/databases/scylladb.toml`) | P07.S06 |
| DBS-029 | PostGIS and TimescaleDB | P | 🟡 | Implemented in the commit of P07.S06 on 2026-12-05: `Postgis` and `Timescaledb` on the shared engine path (`Engine` in `core/crates/oxploy-infra/src/databases/types.rs`; `PostgisStore` and `TimescaledbStore` in `store.rs`), with `GET` and `POST /postgis` and `/timescaledb` and their companion routes. The deploy starts `postgis/postgis:16-3.4` and `timescale/timescaledb:latest-pg16` with `POSTGRES_DB`, `POSTGRES_USER` and `POSTGRES_PASSWORD`, a `/var/lib/postgresql/data` volume, the `psql` probe and the init directory of Postgres; a custom config is the Postgres one, to which a TimescaleDB database adds `shared_preload_libraries = 'timescaledb'` when the file leaves it out; a password change runs `ALTER USER`. `POST /backups/{id}/manual/postgis` and `manual/timescaledb` dump with `pg_dump --format=custom` into S3 (`postgis` and `timescaledb` joined the `database_type` enum in `core/crates/oxploy-infra/src/db/migrations/m20261205_000004_add_postgis_and_timescaledb_backup_types.rs`), `POST /{engine}/{id}/import` takes the dump back through `pg_restore` or `psql`, and `POST /backups/{id}/restore` answers 501 for them as for ClickHouse and SQLite (BAK-026). The deploy makes no `timescaledb` extension, which the image makes neither: that is `CREATE EXTENSION timescaledb` by hand or by an init script. Not yet verified: that is the final pass (D-21). | P07.S06 |
| DBS-030 | Logical databases and users: create, privileges, per-database restore | P | ❌ | `ref/pier/crates/pier-core/src/api/databases.rs` | P07.S07 |
| DBS-031 | Major version upgrade and data-directory repair | PT | ❌ | `ref/pier/crates/pier-core/src/api/pgdata_repair.rs`, `ref/temps/crates/temps-providers/src/postgres_upgrade_service.rs` | P07.S07 |
| DBS-033 | S3-compatible storage as a managed service | T | 🟡 | Implemented in the commit of P07.S06 on 2026-12-05: `Rustfs` on the shared engine path, the image Temps' S3 provider runs, with its rows in `engine_database` (`RustfsStore`) and `GET` and `POST /rustfs` and their companion routes. The deploy starts `rustfs/rustfs:1.0.0` with `RUSTFS_ACCESS_KEY` and `RUSTFS_SECRET_KEY` from the row's user and password, a `/data` volume, port 9000 published by `save-connection`, and `curl -sf http://127.0.0.1:9000/health` as its health check; `change-password` stores the new secret for the next rebuild, and it has no database of its own and no dump tool, so no bucket is made for it and there is no backup or import of it. Not yet verified: that is the final pass (D-21). | P07.S06 |
| DBS-034 | Query statistics | T | ❌ | `ref/temps/crates/temps-providers/src/pg_stat_statements.rs` | P07.S07 |
| DBS-035 | KeyDB, Dragonfly, ClickHouse and SQLite in transfers, mounts and reconcile | O | ❌ | Their rows live in `engine_database`, which no transfer, mount or reconcile reads: `core/crates/oxploy-jobs/src/transfer.rs` and `core/crates/oxploy-api/src/routers/mount.rs` name the six older tables alone, and a dependency edge cannot name them (found in P07.S02) | P07.S08 |
| DBS-036 | A password change keeps the container healthy | O | ❌ | Every probe reads the password from the container's environment, which `change-password` does not touch, so after a change the container reads unhealthy until its next deploy (`health_check` in `core/crates/oxploy-infra/src/databases/types.rs`; found in P07.S02) | P07.S08 |
| DBS-037 | A staged dump goes when its import never runs | O | ❌ | An upload is staged under `imports/` of the data directory and `run_database_import` removes it once the job has run, but an import cancelled while it was queued, or whose database was deleted meanwhile, leaves its file there, up to 10 GiB each (`stage_import` in `core/crates/oxploy-api/src/routers/database.rs`; found in P07.S05) | P07.S09 |

## Steps

### P07.S01 — Prove the current engines
- **Features:** DBS-007, DBS-026
- **Depends on:** P04.S02
- **Refs:** `ref/dokploy/packages/server/src/utils/databases/libsql.ts`
- **Do:** Databases run as plain containers today, even on Swarm; [D-07](../decisions.md#locked-decisions) keeps that for now. Write the parametrized scenario and run it for all six engines. It will find bugs, and fixing them belongs to this step. Add an engine-appropriate health check to each. A deploy must stop reporting `done` while the engine is still starting, and must report a first start that failed. Wire LibSQL's primary and replica mode, with its gRPC and admin ports.
- **Acceptance:** All six pass. Redis rejects an unauthenticated client. A LibSQL replica serves data written on the primary.
- **Verify:** `just e2e db_lifecycle`
- **Size:** M
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the six probes in `health_check` (`core/crates/oxploy-jobs/src/db_deploy.rs`) pass on the official images and that a deploy reads `running` until they do; the scenario also covers change-password, whose handlers for MySQL, MariaDB and MongoDB were rewritten in this step to run as each engine's root user against the stored application user, and are not run.

### P07.S02 — New engines
- **Features:** DBS-008, DBS-009, DBS-010, DBS-011
- **Depends on:** P07.S01
- **Files:** `core/crates/oxploy-infra/src/databases/types.rs`
- **Refs:** `ref/coolify/app/Actions/Database/StartKeydb.php`, `ref/coolify/app/Actions/Database/StartDragonfly.php`, `ref/coolify/app/Actions/Database/StartClickhouse.php`, `ref/coolify/app/Actions/Database/StartSqlite.php`
- **Do:** The six engine routers are about 800 near-identical lines each. Before adding four more, replace them with one generic engine router driven by an `Engine` enum describing image, volume path, env, health check and dump command. Migrate the existing six, and let the tests catch any change. Then add the new engines, with migrations and backup support where the engine has dump tools.
- **Acceptance:** `db_lifecycle` covers ten engines. The engine routers shrink by at least 3,000 lines. Existing route paths are unchanged.
- **Verify:** `just e2e db_lifecycle`
- **Size:** XL
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first, through `just e2e db_lifecycle` grown to the four new engines, that the six older engines still pass on the shared router, whose paths and bodies did not change, and that a ClickHouse and a SQLite backup reach S3.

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
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that `just e2e db_config` finds a stored `-c max_connections=200` in `SHOW max_connections` on Postgres, MySQL and MariaDB, and that the two config checks (`mysqld --validate-config`, `mongod --outputConfig`) end with 0 in a one-off container of the official images.

### P07.S05 — Import a dump
- **Features:** DBS-023
- **Depends on:** P07.S02, P02.S03
- **Refs:** `ref/coolify/app/Actions/Database/StartDatabaseImport.php`
- **Do:** Accept a multipart upload or an S3 path, stream it to the DB's server, and run the engine's import tool as a queued job with a live log. Set a size limit. Verify the database is empty first, or require an explicit overwrite.
- **Acceptance:** A dump from one database imports into a new one and the row counts match.
- **Verify:** `just e2e db_import`
- **Size:** M
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that `just e2e db_import` carries a row count from one database into a new one on the official images, and that an import into a database that holds something ends without `overwrite`; MongoDB comes first, because its archive is rewritten with `--nsFrom '*.*'`, which the job reports loudly as `nothing was imported` if the tool takes that pattern for nothing.

### P07.S06 — More engines
- **Features:** DBS-027, DBS-028, DBS-029, DBS-033
- **Depends on:** P07.S02
- **Do:** Add each as an engine description on the shared code path from P07.S02, so no new router is needed. Pier's templates are AGPL, so write these from each image's own documentation.
- **Acceptance:** Each engine starts with enforced credentials, keeps its data across a rebuild, and backs up and restores.
- **Verify:** `just e2e db_engines_extra`
- **Size:** L
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). DBS-028 (Cassandra and ScyllaDB) is not done: the step ran out of time after Valkey, PostGIS, TimescaleDB and RustFS, and the row says what stands in their way. Check first that each of the four starts with enforced credentials and keeps a row written through the published port across a rebuild, and that a PostGIS dump comes back through `import`.

### P07.S07 — Database administration
- **Features:** DBS-030, DBS-031, DBS-034
- **Depends on:** P07.S01
- **Do:** Add create, list and drop for logical databases and users, with privileges and a per-database restore upload, for Postgres and MySQL-family engines. Add a Postgres major upgrade with a forced backup first. Detect a data-directory mismatch and offer repair. Show top queries from `pg_stat_statements` when enabled.
- **Acceptance:** A new user can only reach its own database. An upgrade from 15 to 16 keeps data, and a failed upgrade restores the backup. The stats page lists a test query.
- **Verify:** `just e2e db_admin db_major_upgrade`
- **Size:** L

### P07.S08 — The four new engines everywhere, and a probe that follows a password change
- **Features:** DBS-035, DBS-036
- **Depends on:** P07.S02
- **Do:** Let a clone, a move between servers, a mount and a dependency edge name KeyDB, Dragonfly, ClickHouse and SQLite, by reading their rows from `engine_database` where the six older tables are read, and have reconcile and the live status see them. Make a password change leave the container healthy: the probe reads a password the change keeps current, or the change redeploys the container.
- **Acceptance:** A ClickHouse database clones with its volume data and mounts a file. After `change-password` on any engine the container is healthy again without a manual deploy.
- **Verify:** `just e2e db_new_engines_everywhere password_health`
- **Size:** M

### P07.S09 — A staged dump goes when its import never runs
- **Features:** DBS-037
- **Depends on:** P07.S05
- **Do:** Remove the staged dump of an import that is cancelled while it is still queued, and of one whose database is deleted before its job runs, where recovery already removes what deploys no worker runs leave behind.
- **Acceptance:** An import cancelled from the queue leaves nothing under `imports/` of the data directory.
- **Verify:** `just e2e db_import`
- **Size:** S
