# P02 — Durable job engine

**Depends on:** P00, P01

**Goal:** deploys, backups and restores survive restarts, queue properly, and can be cancelled.

**Why:** today, work runs as `tokio::spawn` inside the HTTP handler (`core/crates/oxploy-api/src/routers/application.rs:638` and 17 other sites). A restart loses it. `apalis` is listed as the queue but no code uses it on `master`.

**Done means:** `crash_recovery` passes, and no router calls `tokio::spawn` to run long work.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| JOB-001 | Durable job queue that survives restarts | DC | ❌ | Handlers spawn tasks directly: `core/crates/oxploy-api/src/routers/application.rs:638` | P02.S01 |
| JOB-002 | All long work goes through the queue | DC | ❌ | 18 `tokio::spawn` sites in routers, for example `core/crates/oxploy-api/src/routers/backup.rs:687` | P02.S03 |
| JOB-003 | Queue listing | D | ❌ | No route; upstream `deployment.queueList` | P02.S04 |
| JOB-004 | Per-server build concurrency that queues | DC | 🟡 | `core/crates/oxploy-jobs/src/concurrency.rs:1` rejects when over the limit; upstream waits | P02.S02 |
| JOB-005 | Queue length limit per server | C | ❌ | Coolify `deployment_queue_limit` | P02.S02 |
| JOB-006 | Cancel a queued or running deployment | DC | 🟡 | Routes exist: `core/crates/oxploy-api/src/routers/compose.rs:906`. No queue to cancel from; stopping running builds is unproven | P02.S05 |
| JOB-007 | Kill a running build | D | 🟡 | Route exists: `core/crates/oxploy-api/src/routers/compose.rs:1026`; unproven | P02.S05 |
| JOB-008 | Cancel superseded deployments | C | ❌ | Coolify `CancelSupersededDeployment`; nothing here | P02.S05 |
| JOB-009 | Clean queues and clear history | D | 🟡 | Routes exist; they will mean something once P02.S01 lands | P02.S04 |
| JOB-010 | Crash recovery | DC | 🟡 | Live: after `kill -9`, the stale deployment is marked `cancelled` at boot (`core/crates/oxploy-cli/src/serve.rs:153`). Nothing is resumed | P02.S06 |
| JOB-011 | Graceful shutdown | O | ❌ | Shutdown stops HTTP only; running jobs are dropped | P02.S06 |
| JOB-012 | Deployment logs persisted and streamed live | DC | ✅ | Logs go under `data_dir`; WS at `core/crates/oxploy-api/src/ws.rs:690` | — |
| JOB-013 | Explicit deployment state machine | O | 🟡 | Status set from many places, for example `core/crates/oxploy-jobs/src/deploy.rs:243` | P02.S01 |
| JOB-014 | Cron scheduler for schedules and backups | DC | ✅ | `core/crates/oxploy-jobs/src/scheduler.rs:106` | — |
| JOB-015 | Missed-run detection and recovery | C | ❌ | Coolify `ScheduledJobManager` and `ScheduledJobRecovered`; a cron missed during downtime is lost | P02.S07 |
| JOB-016 | Remove the unused `apalis` dependency | O | ❌ | `core/crates/oxploy-jobs/Cargo.toml:17` and stale comments in `core/crates/oxploy-jobs/src/job.rs:1` | P02.S01 |
| JOB-017 | Task history: list, inspect and cancel every long task | KPT | ❌ | Komodo records an update per action: `ref/komodo/client/core/rs/src/api/read/update.rs`. Pier: `ref/pier/crates/pier-core/src/api/tasks.rs`. Temps: `ref/temps/crates/temps-projects` | P02.S08 |
| JOB-018 | Reusable task templates | P | ❌ | `ref/pier/crates/pier-core/src/api/tasks.rs` | P02.S08 |

## Steps

### P02.S01 — Add the queue
- **Features:** JOB-001, JOB-013, JOB-016
- **Depends on:** P01.S01
- **Refs:** `ref/coolify/app/Models/ApplicationDeploymentQueue.php`
- **Do:** Implement [D-06](../decisions.md#locked-decisions). New forward migration: `job` table with `id`, `kind`, `payload` (JSON), `server_id`, `status`, `attempt`, `run_after`, `locked_by`, `heartbeat_at`, `created_at`, `started_at`, `finished_at`, `error`. Workers claim work with `SELECT ... FOR UPDATE SKIP LOCKED`. Add a `JobStatus` enum with one transition function; nothing else writes status. Workers refresh `heartbeat_at` every 10 seconds. Delete `apalis` and `apalis-core`. Rename `layer.rs` and rewrite its comments.
- **Acceptance:** Illegal transitions return an error in unit tests. Two workers never claim the same job in a concurrency test on real Postgres. `cargo tree | grep apalis` prints nothing.
- **Verify:** `cargo test -p oxploy-jobs queue_`
- **Size:** L

### P02.S02 — Per-server concurrency that waits
- **Features:** JOB-004, JOB-005
- **Depends on:** P02.S01
- **Files:** `core/crates/oxploy-jobs/src/concurrency.rs`
- **Do:** Move the limit into the claim query: a job is claimable only when running jobs on its server are under `builds_concurrency`. Keep the global default from `web_server_settings`. Remove the reject path. Add `deployment_queue_limit`: enqueue past it returns `429` problem+json with a clear message. Drop the separate advisory lock: the claim now does that job, and keeping both invites deadlocks.
- **Acceptance:** With limit 1, three deploys to one server run in order and none fails. Deploys to different servers run in parallel. Over the queue limit returns 429.
- **Verify:** `just e2e queue_concurrency`
- **Size:** M

### P02.S03 — Move all long work onto the queue
- **Features:** JOB-002
- **Depends on:** P02.S01
- **Do:** Replace each router `tokio::spawn` with an enqueue that returns the job id: application and compose deploys, preview deploys, webhooks, DB deploys, backups, restores. Handlers return `202` with the id. Add a CI check that fails on `tokio::spawn` under `routers/`, with an allow-list for true fire-and-forget work such as metrics.
- **Acceptance:** No long-running work starts outside the queue. The CI check passes and goes red on a new spawn.
- **Verify:** `grep -rn 'tokio::spawn' core/crates/oxploy-api/src/routers` prints only allow-listed lines.
- **Size:** L

### P02.S04 — Queue API
- **Features:** JOB-003, JOB-009
- **Depends on:** P02.S03
- **Do:** Add `GET /deployments/queue` filtered by server and application. Make `clean-queues`, `clear-deployments` and `clean-deployment-queue` act on real rows: they cancel queued jobs and never touch running ones. The listing exists on `implementation` (P00.S07): `queue_list` and `list_by_type` in `oxploy-api/src/routers/deployment.rs`.
- **Acceptance:** A queued job appears in the listing and disappears after clean-queues. A running job is unaffected.
- **Verify:** `just e2e queue_api`
- **Size:** S

### P02.S05 — Cancellation
- **Features:** JOB-006, JOB-007, JOB-008
- **Depends on:** P02.S03
- **Refs:** `ref/coolify/app/Jobs/CancelSupersededDeploymentJob.php`, `ref/coolify/app/Enums/CancelPreviousDeployments.php`
- **Do:** Queued job: mark cancelled. Running job: set `cancel_requested`, and have the worker poll it and kill the build process or container, then clean up the temp dirs. P03.S02 extends this to remote servers. Add a per-application setting for superseding: `never`, `queued_only`, `queued_and_running`. Keep the behaviour list and the 30 test cases of `cancel.rs` on `implementation` (P00.S07); do not port the code.
- **Acceptance:** Cancelling mid-build stops the process within 10 seconds, leaves the previous version serving, and leaves no orphan container.
- **Verify:** `just e2e deploy_cancel`
- **Size:** M

### P02.S06 — Crash recovery and shutdown
- **Features:** JOB-010, JOB-011
- **Depends on:** P02.S03
- **Do:** On boot, jobs with a stale heartbeat become `interrupted`. Idempotent kinds (deploy, proxy sync) requeue once; backups and restores are marked failed with a clear reason and a notification. On SIGTERM: stop claiming, wait up to 30 seconds, then release held jobs so they requeue. Replace `cancel_stale_running_deployments`.
- **Acceptance:** `crash_recovery` scenario passes: kill -9 mid-deploy, restart, and the deployment resolves with no manual steps.
- **Verify:** `just e2e crash_recovery`
- **Size:** M

### P02.S07 — Missed-run recovery
- **Features:** JOB-015
- **Depends on:** P02.S01
- **Refs:** `ref/coolify/app/Jobs/ScheduledJobManager.php`, `ref/coolify/app/Models/ScheduledJobState.php`
- **Do:** Store `last_fired_at` per cron entry. On boot, for each entry that missed a run in the last 24 hours, run it once if it is a backup and notify if it is anything else. Never replay more than one missed run per entry.
- **Acceptance:** With the server off across a backup's cron time, the backup runs once on boot.
- **Verify:** `just e2e cron_catchup`
- **Size:** S

### P02.S08 — Task history
- **Features:** JOB-017, JOB-018
- **Depends on:** P02.S03
- **Do:** Build on the `job` table. Record who started each task, its target, duration and result. Add list, inspect and cancel routes. Add saved task templates that create a job when run.
- **Acceptance:** Every long action appears in the history with its actor and outcome. A cancelled task ends as `cancelled`. A template runs on demand.
- **Verify:** `just e2e task_history`
- **Size:** M
