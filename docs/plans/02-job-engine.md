# P02 — Durable job engine

**Depends on:** P00, P01

**Goal:** deploys, backups and restores survive restarts, queue properly, and can be cancelled.

**Why:** today, work runs as `tokio::spawn` inside the HTTP handler (`core/crates/oxploy-api/src/routers/application.rs:638` and 17 other sites). A restart loses it. `apalis` is listed as the queue but no code uses it on `master`.

**Done means:** `crash_recovery` passes, and no router calls `tokio::spawn` to run long work.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| JOB-001 | Durable job queue that survives restarts | DC | 🟡 | Implemented on 2026-12-02 in the commit of P02.S06, on the queue of P02.S01: a job that was queued or running when the server was killed is still in the `job` table when it comes back, `recovery::recover_stale` finds the ones whose worker stopped and puts a deploy back on the queue, and the worker pool claims it again, while a job that was still queued needs no recovery at all. The claim, two-worker and lock tests of P02.S01 still stand (`cargo test -p oxploy-jobs queue_`: 22 passed then). Not yet verified: that is the final pass (D-21); no restart with work on the queue has been run. | P02.S06 |
| JOB-002 | All long work goes through the queue | DC | 🟡 | Implemented on 2026-12-02 in the commit of P02.S03: all long-running router work (application, compose, preview, webhook, database deploys across all six engines, backups, and restores) now enqueues onto the durable `job` table returning HTTP 202 with `job_id`, `oxploy serve` starts a `QueueDispatcher` worker pool, and `scripts/check_router_spawns.py` enforces the router `tokio::spawn` allow-list in CI. Not yet verified: that is the final pass (D-21). | P02.S03 |
| JOB-003 | Queue listing | D | 🟡 | Implemented on 2026-12-02 in the commit of P02.S04: `GET /deployments/queue` lists the real `job` rows of the three deployment kinds that are queued, running or `cancel_requested`, oldest first, filtered by `server_id` and `application_id`, and never shows a payload; `GET /deployments/type/{type}` lists deployment rows by application, compose or preview, and answers 400 to any other type. Not yet verified: that is the final pass (D-21). | P02.S04 |
| JOB-004 | Per-server build concurrency that queues | DC | 🟡 | Implemented on 2026-12-02 in the commit of P02.S02: `queue::claim` filters build jobs (`deploy`, `compose_deploy`) against active builds per server using `server.buildsConcurrency` with fallback to `web_server_settings` (default 1) and serializes same-server claims in the claim transaction, while the reject gate (`enforce_builds_concurrency`) and separate deploy-duration advisory lock (`deploy_lock.rs`) are removed. Not yet verified: that is the final pass (D-21). | P02.S02 |
| JOB-005 | Queue length limit per server | C | 🟡 | Implemented on 2026-12-02 in the commit of P02.S02: forward migration `m20261202_000001_add_deployment_queue_limit.rs` adds `deployment_queue_limit` (default 25) to `server` and `web_server_settings` plus `idx_job_server_id_status`, `queue::enqueue` enforces it for build jobs returning `QueueError::QueueFull` mapped by `ApiError::TooManyRequests` to HTTP 429 `application/problem+json`, and `/servers/{id}/deployment-queue-limit` plus `/settings/deployment-queue-limit` read and update it. Not yet verified: that is the final pass (D-21). | P02.S02 |
| JOB-006 | Cancel a queued or running deployment | DC | 🟡 | Implemented on 2026-12-02 in the commit of P02.S05: `POST /applications/{id}/cancel-deployment`, `POST /compose/{id}/cancel-deployment` and `POST /deployments/{id}/kill` go through `queue::request_cancel`, which makes a queued job `cancelled` and a running one `cancel_requested`; `Worker::run_next` polls the row every second, stops the job's `CancelScope`, and ends the job `cancelled` when its handler gave up. A deploy gives up only while it is still cloning, building or pushing, and from the service update on it finishes, so the routes no longer scale the service to 0 or run `compose down`. Not yet verified: that is the final pass (D-21). | P02.S05 |
| JOB-007 | Kill a running build | D | 🟡 | Implemented on 2026-12-02 in the commit of P02.S05: `kill-build` for an application and for a compose asks their running deploy jobs to stop, and the worker kills what that one job started through `CancelScope`: `docker build`, `nixpacks` and `docker login`, each in a process group of its own so the `docker build` a `nixpacks` build runs dies with it, and an API build, pull or push stream is dropped; no other deployment's build is touched, and the old route's container-name match, which no container of this codebase ever had, is gone. Not yet verified: that is the final pass (D-21). | P02.S05 |
| JOB-008 | Cancel superseded deployments | C | 🟡 | Implemented on 2026-12-02 in the commit of P02.S05: forward migration `m20261202_000003_add_application_cancel_superseded.rs` adds `application.cancel_superseded` (`never` by default, `queued_only`, `queued_and_running`), the application API reads it and updates it with a 422 for any other value, and every application deploy enqueue (manual, by token, webhook and preview) calls `cancel::supersede` first on its own deployment line, production or one preview, so the new job never cancels itself. Not yet verified: that is the final pass (D-21). | P02.S05 |
| JOB-009 | Clean queues and clear history | D | 🟡 | Implemented on 2026-12-02 in the commit of P02.S04: `clean-queues` for an application or a compose and `settings/clean-deployment-queue` cancel the queued deployment jobs in their scope through `queue::transition`, and `clear-deployments` cancels the queued jobs of the rows it deletes and keeps a deployment whose job a worker holds. None of the three touches a running job, and they no longer mark `running` deployment rows as cancelled. Not yet verified: that is the final pass (D-21). | P02.S04 |
| JOB-010 | Crash recovery | DC | 🟡 | Implemented on 2026-12-02 in the commit of P02.S06: at boot, and then every ten seconds from the worker pool's sweeper, `recovery::recover_stale` moves every `running` or `cancel_requested` job whose heartbeat is older than 30 seconds to `interrupted` under its row lock, then puts a deploy, compose deploy, database deployment or cleanup back on the queue once (a second interruption fails it) and fails a backup or a restore with a reason and a notification under the event of a completed backup of its kind. At boot `recovery::cancel_never_resumed` cancels the `deployment` rows left `running` that no job names, which replaces `cancel_stale_running_deployments`. Not yet verified: that is the final pass (D-21). | P02.S06 |
| JOB-011 | Graceful shutdown | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S06: on SIGTERM or Ctrl+C the worker pool stops claiming at once, each running job gets 30 seconds to finish, and a worker whose job is still running then kills what the job started, removes its temp directories and moves the job back to `queued`, or to `cancelled` when it had been asked to stop; the pool waits at most the grace period plus ten seconds for a worker before it aborts it. Not yet verified: that is the final pass (D-21). | P02.S06 |
| JOB-012 | Deployment logs persisted and streamed live | DC | ✅ | Logs go under `data_dir`; WS at `core/crates/oxploy-api/src/ws.rs:690` | — |
| JOB-013 | Explicit deployment state machine | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S03: `queue::move_to` now synchronizes the linked `deployment` row's status, timestamps, and `error_message` whenever a job transitions, and the router deploy and backup handlers no longer write `deployment.status` directly. Not yet verified: that is the final pass (D-21). | P02.S03 |
| JOB-014 | Cron scheduler for schedules and backups | DC | ✅ | `core/crates/oxploy-jobs/src/scheduler.rs:106` | — |
| JOB-015 | Missed-run detection and recovery | C | 🟡 | Implemented on 2026-12-02 in the commit of P02.S07: forward migration `m20261202_000004_create_cron_entry.rs` adds the `cron_entry` table, one row per registered cron keyed as the scheduler keys it (a `schedule` id, `backup:{id}`, `cleanup:{server}`) with `first_registered_at` and `last_fired_at`, which the scheduler writes when it registers a cron, deletes when it removes one and updates at every fire. At boot `JobScheduler::catch_up_missed_runs` (`core/crates/oxploy-jobs/src/catchup.rs`), run from `oxploy serve` before the scheduler starts, takes each entry whose last due time within 24 hours is later than its last fire or its registration, writes the row first and then runs a backup once through `fire_backup` or tells the channels of anything else (a scheduled command under `ServerRestart`, because NTF-018 has no event for it; a cleanup under `DockerCleanup`), never more than one run per entry, and the first boot after the migration replays nothing because existing entries get their rows then. Not yet verified: that is the final pass (D-21). | P02.S07 |
| JOB-016 | Remove the unused `apalis` dependency | O | ✅ | `cargo tree` piped into `grep apalis` printed two lines before, `apalis v0.7.4` and `apalis-core v0.7.4`, and prints nothing now. `apalis` is gone from `core/Cargo.toml` and `core/crates/oxploy-jobs/Cargo.toml`, and `Cargo.lock` lost `apalis`, `apalis-core` and `tracing-futures`: 40 lines deleted and none added. The comments that called the payload types and the deploy lock part of apalis are rewritten, and `layer.rs` became `deploy_lock.rs` (since dropped in P02.S02), whose comments said what the lock was and that it was not the queue. Green after, through `~/.local/share/oxploy-sweep/cx`: `cargo tree` piped into `grep apalis` exits 1 with no output; `cargo test -p oxploy-jobs` 208 passed, 0 failed, 3 ignored; `cargo clippy -p oxploy-jobs -p oxploy-infra -p oxploy-test-support --all-targets -- -D warnings` exits 0; `cargo test -p oxploy-api --test toolchain_tests` 6 passed, with the count at 241, the allowance baseline of that commit, because the new test module's allowance displaces one that was dead in `core/crates/oxploy-jobs/src/concurrency.rs`; the `allow`/`expect` baseline is 340 now, as P00.S21 removed the dead outer lint allowances (REP-035); it was 455 after P00.S15 had the guard count inner attributes (REP-026), P00.S17 the four written as a `cfg_attr` (REP-030) and P00.S18 three file-level allowances away with the unused code that needed them (REP-031), and was 242 from audit 1 until P00.S15 (TST-013). Not run: `just e2e`, because the Docker test bed is down; this change renames a module and rewrites comments on the deploy path and changes no deploy logic | — |
| JOB-017 | Task history: list, inspect and cancel every long task | KPT | 🟡 | Implemented on 2026-12-02 in the commit of P02.S08: forward migration `m20261202_000005_add_task_history.rs` adds `actor_type` (a new `job_actor` enum), `actor_id`, `target`, `duration_ms` and `result` to `job`; every enqueue path names its actor through `queue::NewJob::new`, whose constructor takes an `Actor` (user, API key, deploy token, webhook with its provider, a schedule run by hand, system), `queue::enqueue` derives a secret-free `target` from the payload's naming keys, `queue::move_to` adds the time a worker held the job to `duration_ms` when the job leaves that worker, and the handler's result (`DeployResult`, `BackupResult`, ...) is kept in `result` when the job ends `done`. `GET /tasks` (paged, newest first, filtered by status, kind, server, target and actor), `GET /tasks/{id}` and `POST /tasks/{id}/cancel` read them through `oxploy_jobs::tasks` and cancel through `queue::cancel_jobs`; none shows a payload. Not yet verified: that is the final pass (D-21). | P02.S08 |
| JOB-018 | Reusable task templates | P | 🟡 | Implemented on 2026-12-02 in the commit of P02.S08: the `task_template` table holds a name, a job kind and the id of what that kind acts on, with `GET/POST /task-templates`, `GET/DELETE /task-templates/{id}` and `POST /task-templates/{id}/run`; a run needs the permission its manual route needs and puts the same job on the queue through that route (`enqueue_application_deploy`, the new `compose::start_compose_deploy`, `enqueue_database_deploy`), so the history records the user who ran it. A template holds only `deploy`, `compose_deploy` and `database_deploy`; a backup or a restore template is not done yet and answers 400. Not yet verified: that is the final pass (D-21). | P02.S08 |
| JOB-019 | The queue's guard fails on raw SQL against the job table | O | ✅ | Audit 1, 2026-11-26. The raw-SQL half of `queue_status_is_written_by_the_transition_function_alone` (`core/crates/oxploy-jobs/src/queue.rs`) could not fail: it was given each file with every whitespace character removed, while all three of its needles held a space. Reproduced on the tree at `0110b66`: with a planted file running `UPDATE "job" SET "status" = 'running'` under `core/crates`, the guard printed `ok`. Reading real text showed two more gaps. The needles missed a plain string literal, where the quotes are escaped and the statement often runs over a line (`"UPDATE \"job\" SET \"status\" = $1"`, as `core/crates/oxploy-infra/src/db/migrations/m20250907_000003_add_drift_columns.rs:175` writes it), a `\n` escape, and an `INSERT`. And the guard's own file holds raw `UPDATE "job"` in two test helpers, `set_run_after` and `age_heartbeat`, which write `run_after` and `heartbeat_at`, so its check of itself had passed through the same bug. Now the guard reads each file as Postgres would read the SQL in it: lower case, Rust's string escapes resolved, whitespace folded, and every character that cannot be part of a word set off by itself, so a token is a whole word however it is glued. It names every `UPDATE [ONLY] [schema.]job [AS alias] SET` and `INSERT INTO [schema.]job`, and lists all offenders with their statement heads. It judges `queue.rs` by its production code, the part before the `#[cfg(test)]` module, which has to be the file's last item and may hold no line that starts at column 0, since the guard cannot tell a line of a string from an item. It reads comments like string literals and test files like any other, as its identifier needles do, so a comment carrying such a statement is refused, and the message says so. Not seen: a table name assembled at run time, as `format!(r#"UPDATE "{table}" SET "env" = $1 WHERE "{key}" = $2"#)` does in `core/crates/oxploy-infra/src/db/migrations/m20261105_000001_normalize_stored_env.rs:48`; `DELETE`, `TRUNCATE` and `MERGE`, which write no status; and `Query::update().table(Alias::new("job"))`, which builds the statement without the entity, and which no file uses. Test first, through `~/.local/share/oxploy-sweep/cx` with `KACHE_BLAZE=false` (TST-018): with the scan moved behind `job_table_write` and its logic unchanged, `test -p oxploy-jobs --lib queue_` still passed 22 with the offender planted; with the new tests it failed 3 of 25, `queue_guard_reads_raw_sql_as_a_rust_file_carries_it` listing the forms it could not read and the guard reporting `["update \"job\"", "update job "]` from its own test module; and with the original logic put back under the tests as committed, it fails 3 of 25, all twelve forms unread as statements. After the fix: 25 passed, 0 failed. Two of the twelve came later, red first, because the original substring needles would have read them and a first rule here, which set off quotes and dots only, did not (24 passed, 1 failed): `;UPDATE "job"` glued to the statement before it, and a mention set off with backticks. Eight probes planted under `core/crates`, one run each, each made the guard fail by name: a raw string, escaped quotes with a line that runs on, an unquoted `INSERT INTO job`, `job::ActiveModel`, a statement glued to the one before it, a `\n` escape in another crate, the same statement inside `oxploy-api/tests/`, and a comment that carries it. Fourteen mutations of the final code, each reverted, each turned tests red (tests red): the old whitespace-free feeding 1, escaped quotes 1, the `\n` escape 1, the line that runs on 1, `ONLY` 1, the schema 1, the alias 1, `INSERT` 1, the setting-off of tokens 3, a name matched by its prefix 2, the whole file taken as production 2, a test module that may be followed 1, lower case 3. Raw SQL placed in the production code of `queue.rs` itself makes the guard fail. `clippy -p oxploy-jobs --all-targets -- -D warnings` and `fmt -p oxploy-jobs -- --check` exit 0. `cargo test --workspace` exits 0: 2852 passed, 0 failed, 9 ignored, with 277 database tests skipped; `toolchain_tests` passes 6, at the allowance count of that day; the allowance baseline is 340 now and was 242 when this step ran. Not run here: the 19 queue tests that need a database (TST-017), and CI | — |
| JOB-021 | A finished deploy leaves its clone in the temp dir | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S10: `CancelScope::cleanup` (`core/crates/oxploy-jobs/src/cancel.rs`) no longer returns early when the job was not asked to stop, so the directories a job registered are removed every time its handler's future ends, and the worker already calls it after each finished job and each released one (`run_claimed` in `queue.rs`); `clone_and_prepare` still registers `/tmp/oxploy-build-<deployment_id>`, so a deploy that ends `done` or `failed` loses its clone as a cancelled one does. Not yet verified: that is the final pass (D-21). | P02.S10 |
| JOB-020 | Deleting a deployment record leaves its job alone | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S09: `DELETE /deployments/{id}` (`remove_record` in `core/crates/oxploy-api/src/routers/deployment.rs`) cancels, through `queue::cancel_queued` and so `queue::transition`, the queued deployment job that names the record before it deletes the row in the same transaction, answers `409` and deletes nothing while a worker holds that job (`running` or `cancel_requested`), and deletes the row at once when no live job names it; the service `delete_deployment`, which deleted a row whatever its job's state, has no caller left and is removed. Not yet verified: that is the final pass (D-21). | P02.S09 |
| JOB-022 | A deploy refused at enqueue leaves its deployment row running | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S11: `queue::enqueue_in` puts a job into a transaction the caller owns, and every path that makes a `deployment` row for a job now writes that row, the job and what else the path writes first (the `running` status of the application or compose, a preview record, the deployments the new one supersedes) in the one transaction: application deploys (`enqueue_application_deploy`), preview deploys, both webhook fan-outs, the five compose paths through `enqueue_compose_deploy`, database deploys and manual backups. A job the queue refuses, as the 429 of `deployment_queue_limit` does, rolls all of it back; the three restore routes write no deployment row before their job and are unchanged. Not yet verified: that is the final pass (D-21). | P02.S11 |
| JOB-023 | A scheduled backup interrupted by a crash leaves no trace | O | ❌ | The backup cron and the missed-run replay call `fire_backup` (`core/crates/oxploy-jobs/src/scheduler.rs`), which runs `run_backup_by_record` off the queue, while a backup started from the API is a `backup` job. `recovery::recover_stale` therefore never sees a scheduled backup the server was killed during: it is neither resumed nor marked failed, and no channel is told. Found while implementing P02.S07, whose replay runs the same way | P02.S12 |
| JOB-024 | A scheduled cleanup runs off the queue | O | ❌ | The cleanup cron calls `cleanup::run_cleanup` where it stands (`core/crates/oxploy-jobs/src/scheduler.rs:444`), as the backup cron does (JOB-023), so a scheduled cleanup has no `job` row: it is not in the task history (JOB-017), `recovery::recover_stale` never sees it, and it cannot be cancelled. Found while implementing P02.S08 | P02.S13 |
| JOB-025 | A deploy let go during its build leaves its registry login in the temp dir | O | ❌ | `build_dockerfile` (`core/crates/oxploy-jobs/src/build.rs`) logs in with `docker --config` in a directory that `cli_registry_login` creates under the temp dir and keeps on purpose (`tempfile::tempdir()` then `keep()`), and only the return of `build_dockerfile` removes it, through `cli_registry_logout`. When the worker lets the deploy go because the server is shutting down and the grace period is over, the handler's future is dropped where it awaits `docker login` or `docker build`, so the directory stays with the login the CLI wrote into it; the clone is removed on that path and this directory is not. Found while implementing P02.S10 | P02.S14 |
| JOB-026 | A clone left by a deploy whose worker died stays when the job never runs again | O | ❌ | A deploy whose worker is killed leaves `/tmp/oxploy-build-<deployment_id>` where it is, and only a new run of its job removes it, because `clone_and_prepare` (`core/crates/oxploy-jobs/src/deploy.rs`) clears the directory before it clones. When the requeued job never runs again, because it is cancelled while queued, superseded by a newer deploy, failed on a second interruption or has its deployment record deleted, no worker ever calls `CancelScope::cleanup` for it, and the clone stays until the host clears its temp dir. Found while implementing P02.S10 | P02.S15 |

## Steps

### P02.S01 — Add the queue
- **Features:** JOB-016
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
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, against real Postgres and then `just e2e queue_concurrency`, that three queued deploys on a limit-1 server claim in order while another server claims in parallel, and that enqueuing past `deployment_queue_limit` returns 429 problem+json.

### P02.S03 — Move all long work onto the queue
- **Features:** JOB-002, JOB-013
- **Depends on:** P02.S01
- **Do:** Replace each router `tokio::spawn` with an enqueue that returns the job id: application and compose deploys, preview deploys, webhooks, DB deploys, backups, restores. Handlers return `202` with the id. Add a CI check that fails on `tokio::spawn` under `routers/`, with an allow-list for true fire-and-forget work such as metrics. From then a deployment's status changes only where its job's does: the worker moves the job through `queue::transition`, the `deployment` row follows, and the routers stop writing `deployment.status`. That is what finishes JOB-013. A payload carries references, such as `registry_id`, and never a plaintext secret, because `job.payload` is stored as it is given.
- **Acceptance:** No long-running work starts outside the queue. The CI check passes and goes red on a new spawn.
- **Verify:** `grep -rn 'tokio::spawn' core/crates/oxploy-api/src/routers` prints only allow-listed lines.
- **Size:** L
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first that `scripts/check_router_spawns.py` fails on a planted `tokio::spawn` in a router, that enqueued deploys/DB deploys/backups/restores are claimed and executed by the `QueueDispatcher` worker pool in `oxploy serve`, and that `deployment.status` follows `job.status` transitions without plaintext secrets in `job.payload`.

### P02.S04 — Queue API
- **Features:** JOB-003, JOB-009
- **Depends on:** P02.S03
- **Do:** Add `GET /deployments/queue` filtered by server and application. Make `clean-queues`, `clear-deployments` and `clean-deployment-queue` act on real rows: they cancel queued jobs and never touch running ones. The listing exists on `implementation` (P00.S07): `queue_list` and `list_by_type` in `oxploy-api/src/routers/deployment.rs`.
- **Acceptance:** A queued job appears in the listing and disappears after clean-queues. A running job is unaffected.
- **Verify:** `just e2e queue_api`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e queue_api`, that a queued job is in `GET /deployments/queue` and gone after `clean-queues` while a running job stays `running`, and that the `payload ->> 'application_id'` filter runs on the real `payload` column.

### P02.S05 — Cancellation
- **Features:** JOB-006, JOB-007, JOB-008
- **Depends on:** P02.S03
- **Refs:** `ref/coolify/app/Jobs/CancelSupersededDeploymentJob.php`, `ref/coolify/app/Enums/CancelPreviousDeployments.php`
- **Do:** Queued job: mark cancelled. Running job: set `cancel_requested`, and have the worker poll it and kill the build process or container, then clean up the temp dirs. P03.S02 extends this to remote servers. Add a per-application setting for superseding: `never`, `queued_only`, `queued_and_running`. Keep the behaviour list and the 30 test cases of `cancel.rs` on `implementation` (P00.S07); do not port the code.
- **Acceptance:** Cancelling mid-build stops the process within 10 seconds, leaves the previous version serving, and leaves no orphan container.
- **Verify:** `just e2e deploy_cancel`
- **Size:** M
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e deploy_cancel`, that a cancel requested during `docker build` ends the job and its deployment `cancelled` within 10 seconds, kills only that build's process group, removes `/tmp/oxploy-build-<deployment_id>`, and leaves the previous service serving; and that a request made after the service update began ends the job `done`.

### P02.S06 — Crash recovery and shutdown
- **Features:** JOB-010, JOB-011, JOB-001
- **Depends on:** P02.S03
- **Do:** On boot, jobs with a stale heartbeat become `interrupted`. Idempotent kinds (deploy, proxy sync) requeue once; backups and restores are marked failed with a clear reason and a notification. On SIGTERM: stop claiming, wait up to 30 seconds, then release held jobs so they requeue. Replace `cancel_stale_running_deployments`. That run is also what proves JOB-001: the queue resumes after the restart.
- **Acceptance:** `crash_recovery` scenario passes: kill -9 mid-deploy, restart, and the deployment resolves with no manual steps.
- **Verify:** `just e2e crash_recovery`
- **Size:** M
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e crash_recovery`, that a deploy interrupted by `kill -9` is back on the queue within about 40 seconds of the restart and ends `done` with the second page served, and that the harness's 20-second wait after SIGTERM is raised before a shutdown during a deploy is tried.

### P02.S07 — Missed-run recovery
- **Features:** JOB-015
- **Depends on:** P02.S01
- **Refs:** `ref/coolify/app/Jobs/ScheduledJobManager.php`, `ref/coolify/app/Models/ScheduledJobState.php`
- **Do:** Store `last_fired_at` per cron entry. On boot, for each entry that missed a run in the last 24 hours, run it once if it is a backup and notify if it is anything else. Never replay more than one missed run per entry.
- **Acceptance:** With the server off across a backup's cron time, the backup runs once on boot.
- **Verify:** `just e2e cron_catchup`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e cron_catchup`, that a backup whose cron time passed while the server was off runs exactly once on boot and not again on a restart soon after, that `cron_entry.last_fired_at` is written before the replay starts, and that a scheduled command and a cleanup which missed their runs are told of and not run.

### P02.S09 — Deleting a deployment record
- **Features:** JOB-020
- **Depends on:** P02.S03
- **Do:** `DELETE /deployments/{id}` cancels, through `queue::transition`, the queued job that names the deployment before it deletes the row, answers `409` while a worker holds that job, and deletes at once when no live job names it.
- **Acceptance:** A queued deployment deleted from the history never runs. A running one answers 409 and is untouched.
- **Verify:** `just e2e queue_api`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e queue_api`, that deleting the record of a queued deployment answers 200 with `cancelled: 1`, leaves its job `cancelled` and its row gone and never runs it, that deleting a running one answers 409 and leaves both row and job as they were, and that deleting a finished one answers 200 and `cancelled: 0`; no scenario named `queue_api` is in `oxploy-e2e` yet, so the pass writes it first (P02.S04 waits for it too).

### P02.S08 — Task history
- **Features:** JOB-017, JOB-018
- **Depends on:** P02.S03
- **Do:** Build on the `job` table. Record who started each task, its target, duration and result. Add list, inspect and cancel routes. Add saved task templates that create a job when run.
- **Acceptance:** Every long action appears in the history with its actor and outcome. A cancelled task ends as `cancelled`. A template runs on demand.
- **Verify:** `just e2e task_history`
- **Size:** M
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e task_history`, that a deploy started by a user, by the deploy-by-token route and by a webhook is each in `GET /tasks` with its actor, target, duration and outcome, that cancelling a queued task ends it `cancelled`, and that running a saved template puts a job on the queue; a template cannot yet hold a backup or a restore, which the pass should add.

### P02.S10 — Remove the clone of a finished deploy
- **Features:** JOB-021
- **Depends on:** P02.S03
- **Do:** Remove `/tmp/oxploy-build-<deployment_id>` when an application deploy ends, whether it succeeded or failed, and not only when it was cancelled.
- **Acceptance:** After a deploy that succeeds and one that fails, the directory does not exist.
- **Verify:** `just e2e smoke`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e smoke`, that `/tmp/oxploy-build-<deployment_id>` is there while the build runs and is gone after a deploy that ends `done` and after one that ends `failed` (a Dockerfile whose build fails).

### P02.S11 — No deployment row for a job that was not queued
- **Features:** JOB-022
- **Depends on:** P02.S03
- **Do:** Create the `deployment` row and its job in one transaction, or delete the row and leave the application status alone when `queue::enqueue` refuses the job, on every enqueue path: application, preview, compose and database deployments, backups and restores.
- **Acceptance:** A deploy refused with 429 leaves no deployment row behind, and the application's status does not change.
- **Verify:** `just e2e queue_concurrency`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e queue_concurrency`, that an application deploy answered 429 leaves no new `deployment` row, leaves the application's status as it was and, with `cancel_superseded` on, cancels no older deployment, and that a refused compose, preview, webhook, template or import deploy leaves no row either.

### P02.S12 — Scheduled backups go through the queue
- **Features:** JOB-023
- **Depends on:** P02.S07
- **Do:** The backup cron and the missed-run replay enqueue a `backup` job with the payload the API builds for a backup started by hand, instead of running `run_backup_by_record` where they stand. A scheduled backup the server was killed during then fails with a reason and a notification like one started from the API (JOB-010).
- **Acceptance:** A scheduled backup interrupted by `kill -9` is marked failed and told of after the restart.
- **Verify:** `just e2e crash_recovery`
- **Size:** S

### P02.S13 — Scheduled cleanups go through the queue
- **Features:** JOB-024
- **Depends on:** P02.S07
- **Do:** The cleanup cron enqueues a `cleanup` job with the payload the API would build, instead of running `cleanup::run_cleanup` where it stands, so that the run is in the task history with a `schedule` actor and is recovered like any other job (JOB-010).
- **Acceptance:** A scheduled cleanup appears in `GET /tasks`, and one interrupted by `kill -9` goes back on the queue once.
- **Verify:** `just e2e cron_catchup`
- **Size:** S

### P02.S14 — Remove the registry login of a deploy let go during its build
- **Features:** JOB-025
- **Depends on:** P02.S06
- **Do:** Register the `docker --config` directory of `cli_registry_login` with the job's `CancelScope`, so that the worker removes it when it lets a deploy go during `docker login` or `docker build`, as it does the clone, and not only when `build_dockerfile` returns.
- **Acceptance:** A deploy let go by a shutdown while its build runs leaves no directory holding the registry login under the temp dir.
- **Verify:** `just e2e crash_recovery`
- **Size:** S

### P02.S15 — Remove the clone of a deploy that never runs again
- **Features:** JOB-026
- **Depends on:** P02.S06, P02.S10
- **Do:** From the sweeper of the worker pool, remove every `oxploy-build-<deployment_id>` under the temp dir whose deployment has no job that is `running` or `cancel_requested`, so that the clone of a deploy whose worker died goes when its job ends without another run.
- **Acceptance:** After a `kill -9` during a deploy and a cancel of the job it was requeued as, the directory does not exist.
- **Verify:** `just e2e crash_recovery`
- **Size:** S
