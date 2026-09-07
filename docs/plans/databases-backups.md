# Sub-plan: Databases & Backups coverage

> Coverage-audit round 1 (2026-09-07), auditor area 3. Master plan: `docs/master-plan.md` §11.
> Upstream ref: `routers/{postgres,...,backup,destination,volume-backups}.ts`, `services/backup.ts`, `utils/backups/*`, `db/schema/{backups,libsql}.ts`.

## Goal

Database deploys persist data, and the backup subsystem actually works: correct config linkage, scheduled execution, retention, notifications.

## Current state (verified)

All 6 engines have complete lifecycle surface; manual backups/restore for all 7 types work. **But DB deploys create no volume bind (data is ephemeral across redeploys), backup-config creation is broken (`destination_id` set to `service_id`, FK columns never written), and nothing registers backup crons — the scheduler only fires shell-command schedules.**

## Tasks

| # | Pri | Task | Upstream ref | Acceptance |
|---|-----|------|--------------|------------|
| 1 | P0 | DB deploy creates + binds data volume (`{appName}-data`) and attaches shared network so app→DB DNS works | `services/postgres.ts` deploy binds | Redeploy preserves data; app connects by service name |
| 2 | P0 | Backup create: honor destination/bucket/credentials request fields, set real `destination_id` + FK columns; fix libsql classification | `routers/backup.ts:83`, `db/schema/backups.ts` | Manual backup runs end-to-end on fresh config |
| 3 | P0 | Scheduled backups: register DB-backup + volume-backup crons with the scheduler (incl. cancel on delete/disable) | `apps/schedules/src/utils.ts` runJobs types | Cron fires; disabled/deleted schedule stops firing |
| 4 | P1 | Backup update route (schedule/enabled/keepLatest/destination) with reschedule | `routers/backup.ts:193` | Update reschedules live |
| 5 | P1 | Retention settable via API (`keep_latest_count` accepted + applied) | `services/backup.ts` keepLatestNBackups | Rotation keeps N |
| 6 | P1 | `saveExternalPort` publishes host port with port-in-use check + redeploy | `postgres.ts:195-227` | External port reachable; conflict rejected |
| 7 | P1 | DB update mutation (image, databaseName/user, description, command, args, memory/cpu) | `postgres.ts:395` | PATCH route persists + optional redeploy |
| 8 | P1 | readLogs `since` + `search` params; backup-file listing sizes | `postgres.ts:624`, `backup.ts:472` | Filters work |
| 9 | P1 | Backup/restore notifications: invoke dispatch (databaseBackup/volumeBackup events) + ServerThreshold email template | `utils/backups/compose.ts:46` | Success/failure sends to configured channels |
| 10 | P1 | Deployment audit records for backup/restore jobs (logPath) | `compose.ts:31` createDeploymentBackup | Backup runs visible in deployments UI |
| 11 | P2 | Compose-service DB dump mode (metadata credentials, serviceName targeting) | `utils/backups/compose.ts:19` | Dump-mode compose backup restores |
| 12 | P2 | Web-server backup embeds DB dump + encryption key export | `utils/backups/web-server.ts:30` | Restore includes both |
| 13 | P2 | Destination: update route + provider/additionalFlags accepted + testConnection with pre-save creds | `routers/destination.ts:25,48,150` | Full destination CRUD+test |
| 14 | P2 | LibSQL primary/replica nodes (sqldNode) + external gRPC/admin ports — NEW upstream | `db/schema/libsql.ts:57` | Replica config persists + deploys |
| 15 | P2 | Remote DB ops honor server_id (fold with A4) | `postgres.ts:154-183` | DB on remote server deploys/backups/restores |

## Verification gate

`just check`/`just test` green; testcontainers e2e: deploy postgres → write data → redeploy → data survives; backup create → cron fires → restore → data matches.
