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
| BAK-006 | Restore with a live log | D | 🟡 | Implemented in the commit of P08.S01 on 2026-12-05: `POST /backups/{id}/restore-with-logs` and `/restore` (`queue_restore` in `core/crates/oxploy-api/src/routers/backup.rs`) put the restore on the queue with a `deployment` row whose log the job writes while it runs, and `restore-with-logs` answers 202 with the job, that deployment, the log path and `/ws/listen-deployment/{deployment_id}`, the WebSocket of deployments. The log (`run_restore` in `core/crates/oxploy-jobs/src/restore.rs`) says each step, the command, what the tool prints and how many bytes have gone in; a volume and a web-server restore still write no log (P08.S02). Not yet verified: that is the final pass (D-21). | P08.S01 |
| BAK-007 | Compose volume backup and restore | D | ✅ | `POST /backups/{id}/manual/compose`, `/restore/compose` | — |
| BAK-008 | Instance backup and restore | DC | ✅ | `POST /backups/{id}/manual/webserver`, `/restore/webserver` | — |
| BAK-009 | Volume backups: CRUD and run now | DC | 🟡 | `core/crates/oxploy-api/src/routers/volume_backups.rs:82`; missing update, run now, restore | P08.S02 |
| BAK-010 | List backup files | D | ✅ | `GET /backups/{id}/files` | — |
| BAK-011 | Download a backup | D | ❌ | `presign` exists at `core/crates/oxploy-infra/src/s3.rs:275`; no route | P08.S03 |
| BAK-012 | Backup execution history | C | 🟡 | Implemented in the commit of P08.S01 on 2026-12-05: `backup_execution` (`core/crates/oxploy-infra/src/db/migrations/m20261205_000006_create_backup_execution.rs`) holds one row per run of a backup, by hand or by its schedule: `enqueue_backup` (`core/crates/oxploy-jobs/src/backup.rs`) writes it with the job, the queue keeps its status, error, duration and times in step with the job (`sync_backup_execution` and `record_result` in `core/crates/oxploy-jobs/src/queue.rs`), and a run that ends well gets the size and the key of its file. `GET /backups/{id}/executions` lists them newest first, and the manual routes answer with the job and the deployment whose log the backup writes while it runs. Not yet verified: that is the final pass (D-21). | P08.S01 |
| BAK-013 | Second S3 destination (replica) | C | ❌ | Coolify `DatabaseBackupS3Replica`, `VolumeBackupS3Replica` | P08.S04 |
| BAK-014 | Missed backup detection | C | ❌ | Coolify `CheckMissingDatabaseBackupsJob` | P08.S04 |
| BAK-015 | Re-check failing S3 storage | C | ❌ | Coolify `RevalidateUnusableS3StoragesJob` | P08.S04 |
| BAK-016 | Local-only backups | C | ❌ | Coolify keeps dumps on the server if no S3 is set | P08.S03 |
| BAK-017 | Limit CPU used by compression | C | ❌ | Coolify `backup_compression_cpu_percentage` | P08.S03 |
| BAK-018 | Back up before updating Oxploy | C | ❌ | Coolify `is_backup_before_update_enabled` | P16.S04 |
| BAK-020 | Destination provider and extra flags | D | 🟡 | Saved at `core/crates/oxploy-api/src/routers/destination.rs:173`, but nothing passes `additional_flags` to the S3 client | P08.S03 |
| BAK-021 | Delete dead error variant | O | 🟡 | `core/crates/oxploy-infra/src/s3.rs:74` still says S3 is not implemented, though it is | P08.S03 |
| BAK-022 | Point-in-time recovery from a continuous archive | T | ❌ | `ref/temps/crates/temps-providers/src/continuous_archive.rs` | P08.S05 |
| BAK-023 | Restore plan: capability check and dry run | T | ❌ | `ref/temps/crates/temps-backup` | P08.S05 |
| BAK-024 | Emergency export: password-protected archive of env and dumps | P | ❌ | `ref/pier/crates/pier-core/src/export/mod.rs` | P08.S06 |
| BAK-025 | Bunny Storage as a destination | P | ❌ | `ref/pier/crates/pier-core/src/s3/bunny.rs` | P08.S06 |
| BAK-026 | Restore a ClickHouse or SQLite backup | O | ❌ | `POST /backups/{id}/manual/clickhouse` and `manual/sqlite` dump them (P07.S02), but the restore routes answer 501 for a backup linked through `engineDatabaseId` (`resolve_database_credentials` in `core/crates/oxploy-api/src/routers/backup.rs`), which is also how the PostGIS and TimescaleDB backups of P07.S06 are linked, whose dump an import takes back instead | P08.S07 |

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

### P08.S03 — Backup options
- **Features:** BAK-011, BAK-016, BAK-017, BAK-020, BAK-021
- **Depends on:** P08.S01
- **Do:** Add a signed download URL with a short expiry and a permission check. Add local-only mode with its own retention. Run compression under `nice` and a CPU limit. Apply stored `additional_flags` when building the S3 client. Delete the dead `NotImplemented` variant.
- **Acceptance:** A download link works and then expires. A local backup restores. CPU use stays near the limit in a test on a large dump.
- **Verify:** `just e2e backup_options`
- **Size:** M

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

### P08.S06 — Emergency export and Bunny
- **Features:** BAK-024, BAK-025
- **Depends on:** P08.S01
- **Do:** Stream an AES-256 password-protected zip of env vars and local database dumps for a service, a project or a server, leaving nothing on disk. Mark what was skipped, and why, in a manifest. Add Bunny Storage as a destination type.
- **Acceptance:** The archive opens only with the password and contains the env and dump. No temp file remains. A backup round-trips through a fake Bunny server.
- **Verify:** `just e2e emergency_export`
- **Size:** M

### P08.S07 — Restore a ClickHouse or SQLite backup
- **Features:** BAK-026
- **Depends on:** P07.S02, P08.S01
- **Do:** Restore a SQLite dump into the database's file with `sqlite3` and a ClickHouse archive with `RESTORE DATABASE ... FROM File(...)`, as queued jobs with a live log, through `POST /backups/{id}/restore/clickhouse` and `restore/sqlite`. Refuse to overwrite a database that is not empty without an explicit overwrite.
- **Acceptance:** A dump of one ClickHouse database restores into an empty one, and a SQLite dump into a new file, and the row counts match.
- **Verify:** `just e2e backup_restore_engines`
- **Size:** M
