# P08 — Backups and restore

**Depends on:** P00, P01, P02, P03, P07, P13

**Goal:** backups run on schedule, can be seen, and have been proven to restore.

**Done means:** a scheduled backup fires, reaches S3, is restored into a clean database, and the data matches. A missed backup raises an alert.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| BAK-001 | S3 destinations: create, edit, delete, test | DC | ✅ | `core/crates/oxploy-api/src/routers/destination.rs`; `core/crates/oxploy-infra/src/s3.rs:19` | — |
| BAK-002 | Manual database backup, all engines | DC | ✅ | `POST /backups/{id}/manual/*`; live on Postgres | — |
| BAK-003 | Scheduled database backups | DC | ✅ | `core/crates/oxploy-jobs/src/scheduler.rs:106` | — |
| BAK-004 | Retention: keep latest N | DC | ✅ | `core/crates/oxploy-jobs/src/backup.rs:10` | — |
| BAK-005 | Restore a database | DC | ✅ | `core/crates/oxploy-jobs/src/restore.rs:38`; live on Postgres, data came back | — |
| BAK-006 | Restore with a live log | D | 🟡 | Implemented in the commit of P08.S01 on 2026-12-05 and finished in the one of P08.S09: `POST /backups/{id}/restore-with-logs` and `/restore` (`queue_restore` in `core/crates/oxploy-api/src/routers/backup.rs`) put the restore on the queue with a `deployment` row whose log the job writes while it runs, saying each step, the command, what the tool prints and how many bytes have gone in (`run_restore` in `core/crates/oxploy-jobs/src/restore.rs`), and answer 202 with the job, that deployment, the log path and `/ws/listen-deployment/{deployment_id}`, the WebSocket of deployments; the restore of a volume has done the same since P08.S02. `POST /backups/{id}/restore/webserver` (`restore_webserver`) writes the deployment and its job in one transaction and answers the same, and its job (`run_webserver_restore` in `core/crates/oxploy-jobs/src/restore.rs`) says each step, what `tar` prints and how far the archive has got while it extracts into the data directory, on the local server and over SSH (`execute_command_with_stdin_stream_tapping` in `core/crates/oxploy-infra/src/ssh/client.rs`), under a log name made for that run because the archive holds every file the directory had and would write over one it knows. Not yet verified: that is the final pass (D-21): no web-server restore has run. | P08.S01 P08.S09 |
| BAK-007 | Compose volume backup and restore | D | ✅ | `POST /backups/{id}/manual/compose`, `/restore/compose` | — |
| BAK-008 | Instance backup and restore | DC | ✅ | `POST /backups/{id}/manual/webserver`, `/restore/webserver` | — |
| BAK-009 | Volume backups: CRUD and run now | DC | 🟡 | Implemented in the commit of P08.S02 on 2026-12-05: `PATCH /volume-backups/{id}` (`update_volume_backup` in `core/crates/oxploy-api/src/routers/volume_backups.rs`) changes a volume backup, refusing a destination that is gone and a cron the scheduler cannot read, and `POST /volume-backups/{id}/run` (`run_volume_backup_manually`) answers 202 with the job and the deployment whose log it writes. That job (`enqueue_volume_backup` and `stream_volume_to_s3` in `core/crates/oxploy-jobs/src/backup.rs`) archives the volume on the server of its application or compose into `{prefix}/{app_name}/volume/{volume_name}/{time}.tar`, keeps the newest `keep_latest_count` and fails when the volume is not on the server; with `turn_off` set, `hold_volume_still` stops every container running on the volume and scales its Swarm services to zero before the copy, and `let_go_of_volume` starts them again after it on every path, a copy that failed included. `POST /volume-backups/{id}/restore-with-logs` queues the volume restore with a deployment whose log `run_volume_restore` (`core/crates/oxploy-jobs/src/restore.rs`) writes while it runs; a run has no row in `backup_execution`, whose `backup_id` belongs to `backup`, its cron never fires it (BAK-027), and nothing under `admin/src` calls the three routes (P17.S05). Not yet verified: that is the final pass (D-21). | P08.S02 |
| BAK-010 | List backup files | D | ✅ | `GET /backups/{id}/files` | — |
| BAK-011 | Download a backup | D | 🟡 | Implemented in the commit of P08.S03 on 2026-12-05: `GET /backups/{id}/download-url` (`download_url` in `core/crates/oxploy-api/src/routers/backup.rs`) answers `read` on `backup` with a presigned URL for one file of the backup, the newest when none is named, and only for a key that exists under the backup's own application folder. The link works for 600 seconds by default, or for what `expires_in_secs` asks, from 1 to 3600. Not yet verified: that is the final pass (D-21). | P08.S03 |
| BAK-012 | Backup execution history | C | 🟡 | Implemented in the commit of P08.S01 on 2026-12-05: `backup_execution` (`core/crates/oxploy-infra/src/db/migrations/m20261205_000006_create_backup_execution.rs`) holds one row per run of a backup, by hand or by its schedule: `enqueue_backup` (`core/crates/oxploy-jobs/src/backup.rs`) writes it with the job, the queue keeps its status, error, duration and times in step with the job (`sync_backup_execution` and `record_result` in `core/crates/oxploy-jobs/src/queue.rs`), and a run that ends well gets the size and the key of its file. `GET /backups/{id}/executions` lists them newest first, and the manual routes answer with the job and the deployment whose log the backup writes while it runs. Not yet verified: that is the final pass (D-21). | P08.S01 |
| BAK-013 | Second S3 destination (replica) | C | ❌ | Coolify `DatabaseBackupS3Replica`, `VolumeBackupS3Replica` | P08.S04 |
| BAK-014 | Missed backup detection | C | ❌ | Coolify `CheckMissingDatabaseBackupsJob` | P08.S04 |
| BAK-015 | Re-check failing S3 storage | C | ❌ | Coolify `RevalidateUnusableS3StoragesJob` | P08.S04 |
| BAK-016 | Local-only backups | C | ❌ | Coolify keeps dumps on the server if no S3 is set | P08.S03 |
| BAK-017 | Limit CPU used by compression | C | ❌ | Coolify `backup_compression_cpu_percentage` | P08.S03 |
| BAK-018 | Back up before updating Oxploy | C | ❌ | Coolify `is_backup_before_update_enabled` | P16.S04 |
| BAK-020 | Destination provider and extra flags | D | 🟡 | Implemented in the commit of P08.S03 on 2026-12-05: `S3Service::for_destination` (`core/crates/oxploy-infra/src/s3.rs`) builds the client of a stored destination for every route and job that reads one, applying `--s3-force-path-style` and `--s3-checksums-when-required`, and `PATCH /destinations/{id}` refuses any other flag with 422, so none is saved to be ignored; `provider` stays a label the client does not read, as the endpoint and the region say where a destination is. A destination whose stored flags are not that list makes the client an error, not a client without them. Not yet verified: that is the final pass (D-21). | P08.S03 |
| BAK-021 | Delete dead error variant | O | 🟡 | Implemented in the commit of P08.S03 on 2026-12-05: `S3Error` (`core/crates/oxploy-infra/src/s3.rs`) no longer has the `NotImplemented` variant, which nothing built. Not yet verified: that is the final pass (D-21). | P08.S03 |
| BAK-022 | Point-in-time recovery from a continuous archive | T | 🟡 | Implemented in the commit of P08.S05 on 2026-12-05: `backup.walArchiving` (`PATCH /backups/{id}` with `wal_archiving`, for a PostgreSQL backup) makes every run of the backup turn WAL archiving on in its server (`enable_archiving` in `core/crates/oxploy-jobs/src/wal_archive.rs`, restarting the container once when `archive_mode` was off), take a base backup with `pg_basebackup` beside the dump under `{prefix}/{app}/pitr/base/`, and ship the WAL the server archives, gzipped, from a spool in its data directory to `{prefix}/{app}/pitr/wal/`, which the worker pool also does every 30 seconds. `POST /backups/{id}/restore-with-logs` with `restore_to` queues a restore that stops the container, replaces its data directory with the newest base backup that ended before the moment and the archived WAL, and starts it again so PostgreSQL replays up to the moment; the WAL is removed only with the base backup it predates. Not yet verified: that is the final pass (D-21). | P08.S05 |
| BAK-023 | Restore plan: capability check and dry run | T | 🟡 | Implemented in the commit of P08.S05 on 2026-12-05: `GET /backups/{id}/restore-plan` (`plan_restore` in `core/crates/oxploy-jobs/src/restore_plan.rs`) changes nothing and answers the version of the server that made the backup (read from the header of a custom-format dump, or from the manifest of a base backup) against the target's, the free space of the target's data directory against what the restore writes, what the target holds that the restore replaces and whether its container has the tools the restore runs, with `errors` that refuse it. The restore job writes the same plan into its log and stops on those errors before anything changes, so a dump of a newer major version is not restored into an older one. Not yet verified: that is the final pass (D-21). | P08.S05 |
| BAK-024 | Emergency export: password-protected archive of env and dumps | P | 🟡 | Implemented in the commit of P08.S06 on 2026-12-05: `POST /export/{kind}/{id}`, `kind` being `application`, `compose`, `project` or `server`, with the password in its body (`export_resource` in `core/crates/oxploy-api/src/routers/export.rs`) streams a WinZip AES-256 zip of the env of the scope and of the dumps of the databases on the local server, built in memory (`ExportZip` in `core/crates/oxploy-infra/src/export.rs`) with nothing written to the Oxploy host, and its last entry `manifest.json` says of each thing whether it is `included`, `skipped` (a remote server, an engine without a dump tool, a container that is not running, no env set) or `failed`, with the reason. A dump that fails stays in the archive as far as it got, and a MongoDB with a password gets it in a private file of its own container that is removed once the dump has ended, as the backup job does. Not yet verified: that is the final pass (D-21). | P08.S06 |
| BAK-025 | Bunny Storage as a destination | P | 🟡 | Implemented in the commit of P08.S06 on 2026-12-05: `provider: "bunny"` on a destination (`POST /destinations` and `PATCH /destinations/{id}`; `check_bunny` in `core/crates/oxploy-api/src/routers/destination.rs`) makes `S3Service::for_destination` (`core/crates/oxploy-infra/src/s3.rs`) reach it at the S3 endpoint of its region, `https://{region}-s3.storage.bunnycdn.com` for the regions `de`, `ny`, `sg`, `uk`, `se`, `la`, `jh` and `syd`, as Bunny's public S3 documentation gives it, when it keeps no endpoint, with the bucket as a path of the URL and a checksum only where the operation requires; a Bunny destination with neither an endpoint nor a region that has one is refused with 422. No backup has gone through Bunny, or through a fake one, yet: nothing was run in this phase. Not yet verified: that is the final pass (D-21). | P08.S06 |
| BAK-026 | Restore a ClickHouse or SQLite backup | O | 🟡 | Implemented in the commit of P08.S07 on 2026-12-05: `POST /backups/{id}/restore/clickhouse` and `restore/sqlite` (`restore_engine` in `core/crates/oxploy-api/src/routers/backup.rs`) put the restore on the queue with a `deployment` row whose log the job writes while it runs and answer 202 with the job, that deployment, the log path and `/ws/listen-deployment/{deployment_id}`; `resolve_database_credentials` reads the engine row of such a backup, so `/restore`, `/restore-with-logs` and `/restore-plan` serve it as well, without `overwrite`. The job (`restore_clickhouse` and `restore_sqlite` in `core/crates/oxploy-jobs/src/restore.rs`) plans first as every restore does (`clickhouse_facts` and `sqlite_facts` in `restore_plan.rs`): a database that holds a table is refused before anything changes without `overwrite`, and with it what the database holds is dropped first, as an import drops it; a SQLite dump is streamed into `sqlite3 -bail` against `/var/lib/sqlite/{database}`, and a ClickHouse archive is written under `/var/lib/clickhouse/backups` with the suffix its first bytes say (`.zip`, `.tar` or `.tar.gz`; another file is refused) and restored with `RESTORE DATABASE ... FROM File(...)`, the archive being removed however that ended. Not yet verified: that is the final pass (D-21): no restore has run on a ClickHouse or a SQLite database. | P08.S07 |
| BAK-030 | Restore a PostGIS or TimescaleDB backup through the backup routes | O | 🟡 | Implemented in the commit of P08.S11 on 2026-12-05: `resolve_database_credentials` in `core/crates/oxploy-api/src/routers/backup.rs` reads a row of the shared engine table whose engine is `postgis` or `timescaledb` as it reads a PostgreSQL one, so `POST /backups/{id}/restore`, `/restore-with-logs` and `/restore-plan` queue and plan the restore of its `pg_dump --format=custom` file with `pg_restore --clean --if-exists`, as the user of the row (`postgres` where the row names none, as its dump ran) and on the server of the row, and the worker reads the password from the row when the job runs (`resolve_backup_target` in `core/crates/oxploy-jobs/src/worker.rs`), as it does for the dump. A restore to a moment still answers 501 for such a backup, because no continuous archive is kept of it, and its plan says so. Not yet verified: that is the final pass (D-21): no restore has run on a PostGIS or a TimescaleDB database. | P08.S11 |
| BAK-027 | A volume backup's cron runs it | DC | 🟡 | Implemented in the commit of P08.S08 on 2026-12-05: the cron of every enabled `volume_backup` row whose cron is not blank is registered with the scheduler as `volume_backup:{id}` when the server starts (`load_from_db` and `add_volume_backup_cron` in `core/crates/oxploy-jobs/src/scheduler.rs`), when the row is created, updated or deleted (`create_volume_backup`, `update_volume_backup` and `delete_volume_backup` in `core/crates/oxploy-api/src/routers/volume_backups.rs`, where `POST /volume-backups` now refuses a cron the scheduler cannot read with 400) and by the DST sweep, and when it fires, or when a run that fell due while the server was off is caught up at boot (`CronEntry::VolumeBackup` in `core/crates/oxploy-jobs/src/catchup.rs`), `fire_volume_backup` puts on the queue the job `POST /volume-backups/{id}/run` starts, through `queue_volume_backup` (`core/crates/oxploy-jobs/src/backup.rs`), with the volume backup's id as the schedule that started it. Not yet verified: that is the final pass (D-21). | P08.S08 |
| BAK-028 | A container stopped for a volume backup is started again after its worker dies | C | 🟡 | Implemented in the commit of P08.S08 on 2026-12-05: a run of a volume backup with `turn_off` keeps a row in `volume_backup_hold` (`core/crates/oxploy-infra/src/db/migrations/m20261205_000009_create_volume_backup_hold.rs`), keyed by its job and naming its server, each container it stopped and each Swarm service it scaled to zero with the replicas it had; the row is written before each stop and emptied as each is started again, so that it always names what is still stopped (`VolumeHold` in `core/crates/oxploy-jobs/src/backup.rs`), and `let_go_of_unheld_volumes` (`core/crates/oxploy-jobs/src/recovery.rs`), at boot and in every sweep, locks the row of the run and, when no worker holds it, starts again what the row names on that server, keeping only what could not be started for the next sweep. Not yet verified: that is the final pass (D-21). | P08.S08 |
| BAK-029 | A restore without a named file finds none, or not the newest | O | 🟡 | Implemented in the commit of P08.S10 on 2026-12-05: `newest_backup_file` (`core/crates/oxploy-jobs/src/backup.rs`) is the one function every route reads when a request names no file, and it lists every page of the folder the job writes into (`backup_file_folder`), so `POST /backups/{id}/restore/webserver` and `restore/compose` look under `backups/{app}/web-server/` and `backups/{app}/compose/` and no longer under `backups/{app}/webserver/`, as do `restore`, `restore-with-logs`, the engine restores, `restore-plan`, `download-url` and the restore of a volume backup. Only the files the job writes are candidates, so the encryption key a web-server backup stores beside its archive is never picked. Not yet verified: that is the final pass (D-21). | P08.S10 |
| BAK-031 | Rotation counts a web-server backup's exported key as a backup | O | 🟡 | Implemented in the commit of P08.S12 on 2026-12-05: `rotate_under` (`core/crates/oxploy-jobs/src/backup.rs`) lists every page of the folder (`list_every_object_with_sizes`) and counts only the files with the extension the job writes there, and `rotation_plan` in that file says what goes, a dump and the key exported beside it (`encryption_key_key`, which the run now reads as well) being one backup, so `keep_latest_count` dumps stay with their keys and a key is deleted only once its dump is gone. A key left without its dump is deleted as well, which removes what the rotation left behind before. Not yet verified: that is the final pass (D-21): nothing has run against a destination. | P08.S12 |

## Steps

### P08.S01 — Execution history and live restore log
- **Features:** BAK-006, BAK-012
- **Depends on:** P02.S03
- **Do:** Add a `backup_execution` table: job id, status, size, duration, file key, error. Write one row per run. Stream backup and restore logs through the same WS as deployments. Return real output from `restore-with-logs`.
- **Acceptance:** Each run makes one row, with size. A failed run stores the error. The restore log streams live.
- **Verify:** `just e2e backup_restore_postgres backup_history`
- **Size:** M
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first, through `just e2e backup_restore_postgres`, that the run leaves one `backup_execution` row with a size and its key, and that the log of the deployment of `restore-with-logs` grows while the restore runs; `backup_history` is not written, so the verification pass has to bring it, with a failed run and its stored error.

### P08.S02 — Complete volume backups
- **Features:** BAK-009
- **Depends on:** P08.S01, P03.S03
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/volume-backups.ts`, `ref/coolify/app/Jobs/VolumeBackupJob.php`
- **Do:** Add update, run now and restore-with-logs. Stop the container while copying if the setting requires it, and always restart it, even after a failure. `run_volume_backup_manually` and `restore_volume_backup_with_logs` on `implementation` (P00.S07) are the starting point.
- **Acceptance:** A volume backed up and restored has matching checksums. A failure during backup still restarts the container.
- **Verify:** `just e2e volume_backup_restore`
- **Size:** M
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets the `volume_backup_restore` scenario the Verify line names, which it does not have: a volume backed up with `turn_off` and restored through `POST /volume-backups/{id}/restore-with-logs` with matching checksums, and a copy that fails with its container running again.

### P08.S03 — Backup options
- **Features:** BAK-011, BAK-016, BAK-017, BAK-020, BAK-021
- **Depends on:** P08.S01
- **Do:** Add a signed download URL with a short expiry and a permission check. Add local-only mode with its own retention. Run compression under `nice` and a CPU limit. Apply stored `additional_flags` when building the S3 client. Delete the dead `NotImplemented` variant.
- **Acceptance:** A download link works and then expires. A local backup restores. CPU use stays near the limit in a test on a large dump.
- **Verify:** `just e2e backup_options`
- **Size:** M
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Not done yet, and left for the verification pass: the local-only mode with its own retention (BAK-016) and compression under `nice` with a CPU limit (BAK-017); `backup.destinationId` is NOT NULL (`m20250511_000008_create_infra_tables.rs:109`) so no backup can be without a destination, and only `pg_dump` and a ClickHouse archive compress, inside the database's container, so there is no step of Oxploy's own whose CPU a limit could bound. Check first that `GET /backups/{id}/download-url` works and then expires, which the runner cannot do yet because `backup_options` is not a scenario it has.

### P08.S04 — Backup safety net
- **Features:** BAK-013, BAK-014, BAK-015
- **Depends on:** P08.S01, P13.S01
- **Refs:** `ref/coolify/app/Jobs/CheckMissingDatabaseBackupsJob.php`, `ref/coolify/app/Jobs/RevalidateUnusableS3StoragesJob.php`, `ref/coolify/app/Models/DatabaseBackupS3Replica.php`
- **Do:** Upload to a replica destination after the primary, with a replica failure reported as a warning and not as a failed backup. An hourly job alerts when a schedule has no success within 1.5 times its interval. Mark failing storage unusable and re-test it hourly.
- **Acceptance:** Blocking the primary S3 target produces one alert, and recovery clears it. A replica holds a copy.
- **Verify:** `just e2e backup_safety_net`
- **Size:** M

### P08.S05 — Restore plans and point-in-time recovery
- **Features:** BAK-022, BAK-023
- **Depends on:** P08.S01
- **Do:** Before a restore, report what will happen: version match, free disk, and data that would be lost. For Postgres, add WAL archiving to the destination, and restore to a chosen timestamp.
- **Acceptance:** A version mismatch is reported before anything changes. A restore to a timestamp brings back the row written before it and not the row written after it.
- **Verify:** `just e2e restore_plan postgres_pitr`
- **Size:** L
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets the `restore_plan` and `postgres_pitr` scenarios the Verify line names, which it does not have, and exercise the parts that run inside the database's container first (the `archive_command` with `gzip`, `pg_basebackup` as the owner of the data directory, the helper containers of the database's own image), because none of them ran on a database.

### P08.S06 — Emergency export and Bunny
- **Features:** BAK-024, BAK-025
- **Depends on:** P08.S01
- **Do:** Stream an AES-256 password-protected zip of env vars and local database dumps for a service, a project or a server, leaving nothing on disk. Mark what was skipped, and why, in a manifest. Add Bunny Storage as a destination type.
- **Acceptance:** The archive opens only with the password and contains the env and dump. No temp file remains. A backup round-trips through a fake Bunny server.
- **Verify:** `just e2e emergency_export`
- **Size:** M
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets the `emergency_export` scenario the Verify line names, which it does not have: an archive that opens only with its password and holds the env and the dump, no file left in the temporary directory of the Oxploy host, and a backup and a restore through a fake Bunny server; the parts that run inside a database's container (every dump command, the MongoDB password file, the ClickHouse archive and its removal) have never run on a database.

### P08.S07 — Restore a ClickHouse or SQLite backup
- **Features:** BAK-026
- **Depends on:** P07.S02, P08.S01
- **Do:** Restore a SQLite dump into the database's file with `sqlite3` and a ClickHouse archive with `RESTORE DATABASE ... FROM File(...)`, as queued jobs with a live log, through `POST /backups/{id}/restore/clickhouse` and `restore/sqlite`. Refuse to overwrite a database that is not empty without an explicit overwrite.
- **Acceptance:** A dump of one ClickHouse database restores into an empty one, and a SQLite dump into a new file, and the row counts match.
- **Verify:** `just e2e backup_restore_engines`
- **Size:** M
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets the `backup_restore_engines` scenario the Verify line names, which it does not have, and that a ClickHouse backup is one file that the server reads back: the backup of P07.S02 reads `oxploy-<time>.backup` with `cat`, and nothing has run on a ClickHouse database to say what `BACKUP ... TO File(...)` leaves there or whether the image lets the server read `File()` under `/var/lib/clickhouse/backups`.

### P08.S08 — Volume backup schedule and restart recovery
- **Features:** BAK-027, BAK-028
- **Depends on:** P08.S02
- **Refs:** `ref/dokploy/packages/server/src/utils/volume-backups/utils.ts`, `ref/coolify/app/Jobs/VolumeBackupRecoveryJob.php`
- **Do:** Register the cron of every enabled `volume_backup` row with the scheduler when the server starts and when the row is created, updated or deleted, and when it fires put on the queue the job that `POST /volume-backups/{id}/run` starts, as an entry of the catch-up. Record on the run what it stopped, and have the sweeper start it again when the worker that ran it is dead.
- **Acceptance:** A volume backup with a cron runs with nobody starting it, and a run whose worker is killed mid-copy leaves its container running again.
- **Verify:** `just e2e volume_backup_schedule`
- **Size:** M
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets the `volume_backup_schedule` scenario the Verify line names, which it does not have, and that a run whose worker is killed mid-copy leaves its row in `volume_backup_hold` written before its first stop and its container running again after the next sweep, since none of this has run against a Docker daemon.

### P08.S09 — Web-server restore with a live log
- **Features:** BAK-006
- **Depends on:** P08.S01
- **Do:** Give the job of `POST /backups/{id}/restore/webserver` a deployment and a log, as the restore of a volume has since P08.S02: each step, what `tar` prints and how far the archive has got go to that log while it runs, and the route answers 202 with the job, the deployment and `/ws/listen-deployment/{deployment_id}`.
- **Acceptance:** The restore log streams live.
- **Verify:** `just e2e webserver_restore_logs`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets the `webserver_restore_logs` scenario the Verify line names, which it does not have, and that the log of the deployment of a web-server restore grows while `tar` extracts the archive into the data directory, which nothing has run to show.

### P08.S10 — A restore without a named file finds the newest one
- **Features:** BAK-029
- **Depends on:** P08.S03
- **Do:** Find the newest file of a backup in one function that every route reads: it knows where the job writes each kind of backup (`web-server`, `compose` and the engines) and reads every page of the listing. `resolve_latest_s3_key` and `restore_compose_volume` go through it.
- **Acceptance:** A web-server backup and a compose backup restore without `s3_key`, and a backup with more than a thousand files restores the newest one.
- **Verify:** `just e2e backup_restore_newest`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets the `backup_restore_newest` scenario the Verify line names, which it does not have, and that a web-server backup and a compose backup restore without `s3_key` and a destination holding more than a thousand files under one folder answers with its newest one; nothing has run against a destination, and `restore-plan` and `download-url` now read the same newest file, where a plan without `s3_key` used to be refused and an empty `restore_to` is now no moment, as the restore reads it.

### P08.S11 — Restore a PostGIS or TimescaleDB backup
- **Features:** BAK-030
- **Depends on:** P07.S06, P08.S07
- **Do:** Let `resolve_database_credentials` read a PostGIS or TimescaleDB row as it reads a PostgreSQL one, so that `POST /backups/{id}/restore`, `/restore-with-logs` and `/restore-plan` restore its `pg_dump` archive with `pg_restore`, as the user of the row and on the server of the row.
- **Acceptance:** A PostGIS backup restores into an empty database of the same major version, and the rows of its tables come back.
- **Verify:** `just e2e backup_restore_postgis`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets the `backup_restore_postgis` scenario the Verify line names, which it does not have, and that `pg_restore --clean --if-exists` brings the tables of a PostGIS dump back inside the `postgis/postgis` image, since nothing has run on a PostGIS or a TimescaleDB database.

### P08.S12 — Rotation keeps the dumps it is told to keep
- **Features:** BAK-031
- **Depends on:** P08.S10
- **Do:** Have `rotate_under` count a web-server backup's dump and the key exported beside it as one backup: `keep_latest_count` dumps stay with their keys, and a key goes with its dump. Read every page of the listing, as `newest_backup_file` does.
- **Acceptance:** A web-server backup that exports its encryption key keeps `keep_latest_count` dumps after three runs and leaves no key without its dump, and a folder of more than a thousand files is left with the keep count.
- **Verify:** `just e2e backup_rotation`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets the `backup_rotation` scenario the Verify line names, which it does not have: a web-server backup with `include_encryption_key` run three times, left with `keep_latest_count` dumps, each with its key, and no key without its dump, and a folder of more than a thousand files left with the keep count, since nothing has run against a destination.
