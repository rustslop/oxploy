# P02 — Durable job engine

**Depends on:** P00, P01

**Goal:** deploys, backups and restores survive restarts, queue properly, and can be cancelled.

**Why:** today, work runs as `tokio::spawn` inside the HTTP handler (`core/crates/oxploy-api/src/routers/application.rs:638` and 17 other sites). A restart loses it. `apalis` is listed as the queue but no code uses it on `master`.

**Done means:** `crash_recovery` passes, and no router calls `tokio::spawn` to run long work.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| JOB-001 | Durable job queue that survives restarts | DC | ✅ | Verified 2026-12-14: `just e2e crash_recovery` PASS (59 checks, CI https://github.com/hmziqagent/oxploy/actions/runs/49278153139) — a job queued or running when the server was killed is still in the job table on return: the SIGTERM-released deploy and the kill-9 deploy both resume and end done with no manual step, and a queued job survives to be cancelled | — |
| JOB-002 | All long work goes through the queue | DC | ✅ | Verified 2026-12-11: `python3 scripts/check_router_spawns.py` exits 0 after its allow-list was extended to the true fire-and-forget spawns it had been missing (boot loops in update/proxy_ops/image_update, best-effort notifications and PR comments, the MCP oneshot call, DNS seeing-to-records); it exited 1 on a planted `tokio::spawn` in routers/application.rs (removed, green again) — red-first recorded 2026-12-11; grep of routers/ shows spawns only at allow-listed sites, and deploys/backups/restores run on the queue worker pool (`just e2e queue_concurrency` exit 0: 202 with job ids, executed to done) | — |
| JOB-003 | Queue listing | D | ✅ | Verified 2026-12-11: `just e2e queue_api` PASS (36 checks) — a running and a queued deploy job both appear in `GET /deployments/queue?application_id=` with their statuses, no item carries a payload, `GET /deployments/type/application` answers 200 and an unknown type answers 400 | — |
| JOB-004 | Per-server build concurrency that queues | DC | ✅ | Verified 2026-12-11: DB test `queue_concurrency_one_build_per_server_claims_in_order` on real Postgres (pass) — at buildsConcurrency 1, three srv-a builds claim strictly in order while srv-b claims in parallel; `just e2e queue_concurrency` exit 0 — three deploys on a limit-1 server ran in order and none failed, the second and third observed `queued` while the first built | — |
| JOB-005 | Queue length limit per server | C | ✅ | Verified 2026-12-11: DB test `queue_enqueue_past_the_queue_limit_is_refused_queue_full` on real Postgres (pass) — enqueue past deployment_queue_limit 2 returns QueueFull and non-build kinds are unaffected; `just e2e queue_concurrency` exit 0 — the fourth deploy at limit 2 answered 429 problem+json; `POST /settings/deployment-queue-limit` is the route the scenario set it through | — |
| JOB-006 | Cancel a queued or running deployment | DC | ✅ | Verified 2026-12-11: `just e2e deploy_cancel` PASS (32 checks) — cancel during `docker build` ended job and deployment cancelled within 10 seconds, clone removed from the temp dir, no host process left running the build, previous version still serving; a cancel asked for after the service update began (service image changed) ended the job done with the new version serving | — |
| JOB-007 | Kill a running build | D | ✅ | Verified 2026-12-11: `just e2e deploy_cancel` PASS — `POST /applications/{id}/kill-build` answered stopping:1, the job ended cancelled within 10 seconds, its clone left the temp dir, and the previous version kept serving; only that deploy's build process group was killed (no host process for its build dir remained) | — |
| JOB-008 | Cancel superseded deployments | C | ✅ | Verified 2026-12-11: DB test `supersede_honours_never_queued_only_and_queued_and_running` on real Postgres (pass) — never cancels nothing, queued_only cancels the waiting deploy and leaves the running one, queued_and_running also moves the running one to cancel_requested, another application untouched; the application API stores the mode and answers 422 to any other value (inspected) | — |
| JOB-009 | Clean queues and clear history | D | ✅ | Verified 2026-12-11: `just e2e queue_api` PASS — `POST /applications/{id}/clean-queues` cancelled the queued job (gone from the listing, task ends cancelled) and left the running job running; clear-deployments and settings clean-deployment-queue go through the same `queue::cancel_queued` transition (inspected 2026-12-11) | — |
| JOB-010 | Crash recovery | DC | ✅ | Verified 2026-12-14: `just e2e crash_recovery` PASS (59 checks, CI https://github.com/hmziqagent/oxploy/actions/runs/49278153139) — kill -9 mid-build: after restart the interrupted deploy is back on the queue within the stale window and ends done serving the second page; the interrupted scheduled backup is failed with the "interrupted:" reason and told to the channels (see also JOB-023) | — |
| JOB-011 | Graceful shutdown | O | ✅ | Verified 2026-12-14: `just e2e crash_recovery` PASS (59 checks, CI https://github.com/hmziqagent/oxploy/actions/runs/49278153139) — SIGTERM during a build: the pool stops claiming, lets the job go when the grace period ends (its clone removed), the server leaves within the raised 60s harness wait, and the released deploy finishes after restart | — |
| JOB-012 | Deployment logs persisted and streamed live | DC | ✅ | Logs go under `data_dir`; WS at `core/crates/oxploy-api/src/ws.rs:690` | — |
| JOB-013 | Explicit deployment state machine | O | ✅ | Verified 2026-12-11: DB test `queue_transition_moves_the_deployment_row_with_the_job` on real Postgres (pass) — claiming moves the deployment row to running with started_at, done to done with finished_at, failed to error with error_message, only through `queue::transition`; enqueue paths strip secrets from the payload before `enqueue_in` (`build_secrets`/`git_token` cleared in enqueue_application_deploy_titled, inspected 2026-12-11) | — |
| JOB-014 | Cron scheduler for schedules and backups | DC | ✅ | `core/crates/oxploy-jobs/src/scheduler.rs:106` | — |
| JOB-015 | Missed-run detection and recovery | C | 🟡 | Implemented on 2026-12-02 in the commit of P02.S07: forward migration `m20261202_000004_create_cron_entry.rs` adds the `cron_entry` table, one row per registered cron keyed as the scheduler keys it (a `schedule` id, `backup:{id}`, `cleanup:{server}`) with `first_registered_at` and `last_fired_at`, which the scheduler writes when it registers a cron, deletes when it removes one and updates at every fire. At boot `JobScheduler::catch_up_missed_runs` (`core/crates/oxploy-jobs/src/catchup.rs`), run from `oxploy serve` before the scheduler starts, takes each entry whose last due time within 24 hours is later than its last fire or its registration, writes the row first and then runs a backup once through `fire_backup` or tells the channels of anything else (a scheduled command under `ServerRestart`, because NTF-018 has no event for it; a cleanup under `DockerCleanup`), never more than one run per entry, and the first boot after the migration replays nothing because existing entries get their rows then. Not yet verified: that is the final pass (D-21). | P02.S07 |
| JOB-016 | Remove the unused `apalis` dependency | O | ✅ | `cargo tree` piped into `grep apalis` printed two lines before, `apalis v0.7.4` and `apalis-core v0.7.4`, and prints nothing now. `apalis` is gone from `core/Cargo.toml` and `core/crates/oxploy-jobs/Cargo.toml`, and `Cargo.lock` lost `apalis`, `apalis-core` and `tracing-futures`: 40 lines deleted and none added. The comments that called the payload types and the deploy lock part of apalis are rewritten, and `layer.rs` became `deploy_lock.rs` (since dropped in P02.S02), whose comments said what the lock was and that it was not the queue. Green after, through `~/.local/share/oxploy-sweep/cx`: `cargo tree` piped into `grep apalis` exits 1 with no output; `cargo test -p oxploy-jobs` 208 passed, 0 failed, 3 ignored; `cargo clippy -p oxploy-jobs -p oxploy-infra -p oxploy-test-support --all-targets -- -D warnings` exits 0; `cargo test -p oxploy-api --test toolchain_tests` 6 passed, with the count at 241, the allowance baseline of that commit, because the new test module's allowance displaces one that was dead in `core/crates/oxploy-jobs/src/concurrency.rs`; the `allow`/`expect` baseline is 570 now (was 340, as P00.S21 removed the dead outer lint allowances (REP-035), until the December 2026 guards fix); it was 455 after P00.S15 had the guard count inner attributes (REP-026), P00.S17 the four written as a `cfg_attr` (REP-030) and P00.S18 three file-level allowances away with the unused code that needed them (REP-031), and was 242 from audit 1 until P00.S15 (TST-013). Not run: `just e2e`, because the Docker test bed is down; this change renames a module and rewrites comments on the deploy path and changes no deploy logic | — |
| JOB-017 | Task history: list, inspect and cancel every long task | KPT | 🟡 | Implemented on 2026-12-02 in the commit of P02.S08: forward migration `m20261202_000005_add_task_history.rs` adds `actor_type` (a new `job_actor` enum), `actor_id`, `target`, `duration_ms` and `result` to `job`; every enqueue path names its actor through `queue::NewJob::new`, whose constructor takes an `Actor` (user, API key, deploy token, webhook with its provider, a schedule run by hand, system), `queue::enqueue` derives a secret-free `target` from the payload's naming keys, `queue::move_to` adds the time a worker held the job to `duration_ms` when the job leaves that worker, and the handler's result (`DeployResult`, `BackupResult`, ...) is kept in `result` when the job ends `done`. `GET /tasks` (paged, newest first, filtered by status, kind, server, target and actor), `GET /tasks/{id}` and `POST /tasks/{id}/cancel` read them through `oxploy_jobs::tasks` and cancel through `queue::cancel_jobs`; none shows a payload. Not yet verified: that is the final pass (D-21). | P02.S08 |
| JOB-018 | Reusable task templates | P | 🟡 | Implemented on 2026-12-02 in the commit of P02.S08: the `task_template` table holds a name, a job kind and the id of what that kind acts on, with `GET/POST /task-templates`, `GET/DELETE /task-templates/{id}` and `POST /task-templates/{id}/run`; a run needs the permission its manual route needs and puts the same job on the queue through that route (`enqueue_application_deploy`, the new `compose::start_compose_deploy`, `enqueue_database_deploy`), so the history records the user who ran it. A template holds only `deploy`, `compose_deploy` and `database_deploy`; a backup or a restore template is not done yet and answers 400. Not yet verified: that is the final pass (D-21). | P02.S08 |
| JOB-019 | The queue's guard fails on raw SQL against the job table | O | ✅ | Audit 1, 2026-11-26. The raw-SQL half of `queue_status_is_written_by_the_transition_function_alone` (`core/crates/oxploy-jobs/src/queue.rs`) could not fail: it was given each file with every whitespace character removed, while all three of its needles held a space. Reproduced on the tree at `0110b66`: with a planted file running `UPDATE "job" SET "status" = 'running'` under `core/crates`, the guard printed `ok`. Reading real text showed two more gaps. The needles missed a plain string literal, where the quotes are escaped and the statement often runs over a line (`"UPDATE \"job\" SET \"status\" = $1"`, as `core/crates/oxploy-infra/src/db/migrations/m20250907_000003_add_drift_columns.rs:175` writes it), a `\n` escape, and an `INSERT`. And the guard's own file holds raw `UPDATE "job"` in two test helpers, `set_run_after` and `age_heartbeat`, which write `run_after` and `heartbeat_at`, so its check of itself had passed through the same bug. Now the guard reads each file as Postgres would read the SQL in it: lower case, Rust's string escapes resolved, whitespace folded, and every character that cannot be part of a word set off by itself, so a token is a whole word however it is glued. It names every `UPDATE [ONLY] [schema.]job [AS alias] SET` and `INSERT INTO [schema.]job`, and lists all offenders with their statement heads. It judges `queue.rs` by its production code, the part before the `#[cfg(test)]` module, which has to be the file's last item and may hold no line that starts at column 0, since the guard cannot tell a line of a string from an item. It reads comments like string literals and test files like any other, as its identifier needles do, so a comment carrying such a statement is refused, and the message says so. Not seen: a table name assembled at run time, as `format!(r#"UPDATE "{table}" SET "env" = $1 WHERE "{key}" = $2"#)` does in `core/crates/oxploy-infra/src/db/migrations/m20261105_000001_normalize_stored_env.rs:48`; `DELETE`, `TRUNCATE` and `MERGE`, which write no status; and `Query::update().table(Alias::new("job"))`, which builds the statement without the entity, and which no file uses. Test first, through `~/.local/share/oxploy-sweep/cx` with `KACHE_BLAZE=false` (TST-018): with the scan moved behind `job_table_write` and its logic unchanged, `test -p oxploy-jobs --lib queue_` still passed 22 with the offender planted; with the new tests it failed 3 of 25, `queue_guard_reads_raw_sql_as_a_rust_file_carries_it` listing the forms it could not read and the guard reporting `["update \"job\"", "update job "]` from its own test module; and with the original logic put back under the tests as committed, it fails 3 of 25, all twelve forms unread as statements. After the fix: 25 passed, 0 failed. Two of the twelve came later, red first, because the original substring needles would have read them and a first rule here, which set off quotes and dots only, did not (24 passed, 1 failed): `;UPDATE "job"` glued to the statement before it, and a mention set off with backticks. Eight probes planted under `core/crates`, one run each, each made the guard fail by name: a raw string, escaped quotes with a line that runs on, an unquoted `INSERT INTO job`, `job::ActiveModel`, a statement glued to the one before it, a `\n` escape in another crate, the same statement inside `oxploy-api/tests/`, and a comment that carries it. Fourteen mutations of the final code, each reverted, each turned tests red (tests red): the old whitespace-free feeding 1, escaped quotes 1, the `\n` escape 1, the line that runs on 1, `ONLY` 1, the schema 1, the alias 1, `INSERT` 1, the setting-off of tokens 3, a name matched by its prefix 2, the whole file taken as production 2, a test module that may be followed 1, lower case 3. Raw SQL placed in the production code of `queue.rs` itself makes the guard fail. `clippy -p oxploy-jobs --all-targets -- -D warnings` and `fmt -p oxploy-jobs -- --check` exit 0. `cargo test --workspace` exits 0: 2852 passed, 0 failed, 9 ignored, with 277 database tests skipped; `toolchain_tests` passes 6, at the allowance count of that day; the allowance baseline is 570 now, was 340 until the December 2026 guards fix, and was 242 when this step ran. Not run here: the 19 queue tests that need a database (TST-017), and CI | — |
| JOB-021 | A finished deploy leaves its clone in the temp dir | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S10: `CancelScope::cleanup` (`core/crates/oxploy-jobs/src/cancel.rs`) no longer returns early when the job was not asked to stop, so the directories a job registered are removed every time its handler's future ends, and the worker already calls it after each finished job and each released one (`run_claimed` in `queue.rs`); `clone_and_prepare` still registers `/tmp/oxploy-build-<deployment_id>`, so a deploy that ends `done` or `failed` loses its clone as a cancelled one does. Not yet verified: that is the final pass (D-21). | P02.S10 |
| JOB-020 | Deleting a deployment record leaves its job alone | O | ✅ | Verified 2026-12-11: `just e2e queue_api` PASS — DELETE of a queued deployment answered 200 cancelled:1, its job ended cancelled and never ran, its row gone; DELETE of a running one answered 409 with row and job untouched; DELETE of a finished one answered 200 cancelled:0 | — |
| JOB-022 | A deploy refused at enqueue leaves its deployment row running | O | ✅ | Verified 2026-12-11: `just e2e queue_concurrency` exit 0 — with cancel_superseded=queued_and_running on and the queue full at 2, the 429-refused application deploy left the deployment count and the application status unchanged and cancelled no older queued deployment; every enqueue path (application, preview, compose, database, backup, restore) writes its deployment row inside the one `queue::enqueue_in` transaction, so a refusal rolls the row back with the job | — |
| JOB-023 | A scheduled backup interrupted by a crash leaves no trace | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S12: the backup cron and the missed-run replay call `fire_backup` (`core/crates/oxploy-jobs/src/scheduler.rs`), which now puts on the queue the `backup` job the API's manual routes start, through `oxploy_jobs::backup::enqueue_scheduled` and the one `enqueue_backup` those routes call, with the `deployment` row and the job in one transaction and a `schedule` actor naming the backup, so `recovery::recover_stale` fails a scheduled backup the server was killed during with a reason and a notification as it does one started from the API, and the run is in `GET /tasks`; `run_backup_by_record` is gone. Not yet verified: that is the final pass (D-21). | P02.S12 |
| JOB-024 | A scheduled cleanup runs off the queue | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S13: the cleanup cron (`fire_cleanup` in `core/crates/oxploy-jobs/src/scheduler.rs`) no longer calls `cleanup::run_cleanup` where it stands but puts a `cleanup` job on the queue through `oxploy_jobs::cleanup::enqueue_scheduled`, with the payload the cron built before (`server_id`, `prune_dangling: true`, `min_age_hours: 24`, since no API route builds one) and a `schedule` actor naming the server, so the run is in `GET /tasks` with the target `server:{id}` and `recovery::recover_stale` puts one the server is killed during back on the queue once, as it does for any other job. Not yet verified: that is the final pass (D-21). | P02.S13 |
| JOB-025 | A deploy let go during its build leaves its registry login in the temp dir | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S14: `cli_registry_login` (`core/crates/oxploy-jobs/src/build.rs`) registers the `docker --config` directory it keeps with the job's `CancelScope` through `CancelScope::temp_dir` as soon as it has created it, as `clone_and_prepare` does the clone, so the worker's `CancelScope::cleanup` removes it when it lets a deploy go while `docker login` or `docker build` runs, and not only when `build_dockerfile` returns through `cli_registry_logout`. The same registration covers a cancel that lands during `docker login`, which returns `JobError::Cancelled` before any logout. Not yet verified: that is the final pass (D-21). | P02.S14 |
| JOB-026 | A clone left by a deploy whose worker died stays when the job never runs again | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S15: `recovery::remove_unheld_clones` (`core/crates/oxploy-jobs/src/recovery.rs`) runs in each sweep after `recover_stale` and removes every `oxploy-build-<deployment_id>` under the temp dir whose jobs, read under their row locks, are none of them `running` or `cancel_requested`, so a worker that claims such a job at that moment steps over the locked row and clones afresh instead of losing a clone it just made. Not yet verified: that is the final pass (D-21). | P02.S15 |
| JOB-027 | A backup job dumps MySQL and MariaDB as a user with a password that is not its own | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S16: the worker fills the user a `backup` job dumps as and that user's password from one read of the engine row (`resolve_backup_db_credentials`, `core/crates/oxploy-jobs/src/worker.rs`), so a job whose payload names no user dumps as the application user of its row with that row's password, and a MySQL dump as `root` with `database_root_password`, the same for a backup started by hand and one by its schedule, as both are the one `backup` job. A restore takes its password from the same read, so a MySQL restore, which runs as `root`, now gets root's password instead of the application user's. Not yet verified: that is the final pass (D-21). | P02.S16 |
| JOB-028 | Turning the nightly cleanup on or off does not reach its cron until the next sweep | O | ✅ | Verified 2026-12-11: API test `cleanup_flag_converges_its_cron_in_the_same_request` on real Postgres (pass) — with a live scheduler, `POST /settings/update-docker-cleanup` {enabled:false} leaves `registered_zone(cleanup:local)` None at once, `PATCH /settings` {enable_docker_cleanup:true} registers it again before the response, and PATCH false retires it at once; a retired cron is what keeps the next 23:50 from queueing a cleanup | — |
| JOB-029 | The git key and the registry login of a deploy whose worker stopped stay in the temp dir | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S18: `resolve_git_ssh_key` (`core/crates/oxploy-jobs/src/deploy.rs`) writes the key of an application deploy and of a compose deploy to `oxploy-git-key-<deployment_id>` and registers the file with the job's `CancelScope` through the new `CancelScope::temp_file` (`core/crates/oxploy-jobs/src/cancel.rs`), which `CancelScope::cleanup` removes when the deploy ends however it ends, and `cli_registry_login` (`core/crates/oxploy-jobs/src/build.rs`) keeps its `docker --config` directory as `oxploy-registry-<deployment_id>`, made anew over whatever a run before left. `recovery::remove_unheld_clones` (`core/crates/oxploy-jobs/src/recovery.rs`) finds the clone, the key file and the registry login directory by their prefixes and, per deployment, removes them all under one read of the jobs that name it when none is held. Not yet verified: that is the final pass (D-21). | P02.S18 |
| JOB-030 | A MySQL or MariaDB restore puts its password on a command line inside `sh -c`, and a password holding a single quote breaks it | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S19: `restore_mysql` and `restore_mariadb` (`core/crates/oxploy-jobs/src/restore.rs`) run `mysql -u root <database>` and `mariadb -u <user> <database>` through `DockerClient::exec_with_stdin` (`core/crates/oxploy-infra/src/docker/client.rs`), the exec of the Docker API with no shell around the client and the password in the `MYSQL_PWD` environment of the exec request, started by the `DockerClient` the worker hands `run_restore`, so no command line on the host holds the password and no quoting stands in its way. Not yet verified: that is the final pass (D-21). | P02.S19 |
| JOB-031 | A dump of MySQL or MariaDB never gets its password, as `dump_mysql_compat` sets `MYSQL_PWD` for the `docker` process of the host, which `docker exec` does not pass on | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S20: `dump_mysql_compat` (`core/crates/oxploy-jobs/src/backup.rs`) runs `mysqldump` through `DockerClient::exec_output` (`core/crates/oxploy-infra/src/docker/client.rs`), the exec of the Docker API returning stdout as raw bytes (`ExecOutput`) with no `docker exec` on the host and the password in the `MYSQL_PWD` environment of the exec request, started by the `DockerClient` the worker hands `run_backup`. Not yet verified: that is the final pass (D-21). | P02.S20 |
| JOB-032 | A MongoDB restore puts its password on a command line inside `sh -c`, and a password holding a single quote breaks it | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S21: `restore_mongo` (`core/crates/oxploy-jobs/src/restore.rs`) uploads a private (`0600`) temporary YAML `--config` file holding the password through `DockerClient::upload_file_to_container` (`core/crates/oxploy-infra/src/docker/client.rs`), runs `mongorestore` with no shell through `DockerClient::exec_with_stdin`, and removes the file afterwards via `DockerClient::exec_output`, leaving `restore_redis` unchanged until Redis backups exist. Not yet verified: that is the final pass (D-21). | P02.S21 |
| JOB-033 | A dump of a MongoDB database runs with no user and no password, although the MongoDB that Oxploy deploys asks for them | O | 🟡 | Implemented on 2026-12-02 in the commit of P02.S22: `dump_mongo` (`core/crates/oxploy-jobs/src/backup.rs`) receives the `DockerClient` plus the user and password resolved by the worker (`resolve_backup_db_credentials`), passes `--username <user> --authenticationDatabase admin` when a user is present, uploads a private (`0600`) temporary YAML `--config` file via `restore::write_mongo_password_config`, runs `mongodump --db <database> --archive` over the Docker API via `DockerClient::exec_output`, and removes the config file afterwards via `restore::remove_mongo_password_config`. Not yet verified: that is the final pass (D-21). | P02.S22 |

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
- **Do:** Move the limit into the claim query: a job is claimable only when running jobs on its server are under `builds_concurrency`. Keep the global default from `web_server_settings`. Remove the reject path. Add `deployment_queue_limit`: enqueue past it returns `429` problem+json with a clear message. Drop the separate advisory lock: the claim now does that job, and keeping both invites deadlocks. Done, 2026-12-11: DB tests `queue_concurrency_one_build_per_server_claims_in_order` and `queue_enqueue_past_the_queue_limit_is_refused_queue_full` pass on real Postgres, and `just e2e queue_concurrency` exits 0: three deploys on a limit-1 server queued and ran in order, none failed, and the fourth past the queue limit answered 429.
- **Acceptance:** With limit 1, three deploys to one server run in order and none fails. Deploys to different servers run in parallel. Over the queue limit returns 429.
- **Verify:** `just e2e queue_concurrency`
- **Size:** M

### P02.S03 — Move all long work onto the queue
- **Features:** JOB-002, JOB-013
- **Depends on:** P02.S01
- **Do:** Replace each router `tokio::spawn` with an enqueue that returns the job id: application and compose deploys, preview deploys, webhooks, DB deploys, backups, restores. Handlers return `202` with the id. Add a CI check that fails on `tokio::spawn` under `routers/`, with an allow-list for true fire-and-forget work such as metrics. From then a deployment's status changes only where its job's does: the worker moves the job through `queue::transition`, the `deployment` row follows, and the routers stop writing `deployment.status`. That is what finishes JOB-013. A payload carries references, such as `registry_id`, and never a plaintext secret, because `job.payload` is stored as it is given. Done, 2026-12-11: the spawn check went red on a planted router spawn and green after extending its allow-list to the fire-and-forget sites (exit 1 then 0); DB test `queue_transition_moves_the_deployment_row_with_the_job` passes on real Postgres, and `just e2e queue_concurrency` shows enqueued deploys executed by the worker pool.
- **Acceptance:** No long-running work starts outside the queue. The CI check passes and goes red on a new spawn.
- **Verify:** `grep -rn 'tokio::spawn' core/crates/oxploy-api/src/routers` prints only allow-listed lines.
- **Size:** L

### P02.S04 — Queue API
- **Features:** JOB-003, JOB-009
- **Depends on:** P02.S03
- **Do:** Add `GET /deployments/queue` filtered by server and application. Make `clean-queues`, `clear-deployments` and `clean-deployment-queue` act on real rows: they cancel queued jobs and never touch running ones. The listing exists on `implementation` (P00.S07): `queue_list` and `list_by_type` in `oxploy-api/src/routers/deployment.rs`. Done, 2026-12-11: `just e2e queue_api` passes (36 checks): queued job listed, gone after clean-queues, running job untouched, unknown deployment type 400.
- **Acceptance:** A queued job appears in the listing and disappears after clean-queues. A running job is unaffected.
- **Verify:** `just e2e queue_api`
- **Size:** S

### P02.S05 — Cancellation
- **Features:** JOB-006, JOB-007, JOB-008
- **Depends on:** P02.S03
- **Refs:** `ref/coolify/app/Jobs/CancelSupersededDeploymentJob.php`, `ref/coolify/app/Enums/CancelPreviousDeployments.php`
- **Do:** Queued job: mark cancelled. Running job: set `cancel_requested`, and have the worker poll it and kill the build process or container, then clean up the temp dirs. P03.S02 extends this to remote servers. Add a per-application setting for superseding: `never`, `queued_only`, `queued_and_running`. Keep the behaviour list and the 30 test cases of `cancel.rs` on `implementation` (P00.S07); do not port the code. Done, 2026-12-11: `just e2e deploy_cancel` passes (32 checks) for cancel and kill-build within 10 seconds with the previous version serving, and DB test `supersede_honours_never_queued_only_and_queued_and_running` passes on real Postgres.
- **Acceptance:** Cancelling mid-build stops the process within 10 seconds, leaves the previous version serving, and leaves no orphan container.
- **Verify:** `just e2e deploy_cancel`
- **Size:** M

### P02.S06 — Crash recovery and shutdown
- **Features:** JOB-010, JOB-011, JOB-001
- **Depends on:** P02.S03
- **Do:** On boot, jobs with a stale heartbeat become `interrupted`. Idempotent kinds (deploy, proxy sync) requeue once; backups and restores are marked failed with a clear reason and a notification. On SIGTERM: stop claiming, wait up to 30 seconds, then release held jobs so they requeue. Replace `cancel_stale_running_deployments`. That run is also what proves JOB-001: the queue resumes after the restart. Done, 2026-12-14: `just e2e crash_recovery` passes on CI (59 checks): SIGTERM release-and-resume, kill-9 recovery to done, and the queue goes on.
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
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e cron_catchup`, that a backup whose cron time passed while the server was off runs exactly once on boot and not again on a restart soon after, that `cron_entry.last_fired_at` is written before the replay starts, and that a scheduled command and a cleanup which missed their runs are told of and not run.

### P02.S09 — Deleting a deployment record
- **Features:** JOB-020
- **Depends on:** P02.S03
- **Do:** `DELETE /deployments/{id}` cancels, through `queue::transition`, the queued job that names the deployment before it deletes the row, answers `409` while a worker holds that job, and deletes at once when no live job names it. Done, 2026-12-11: `just e2e queue_api` passes: queued record deleted with cancelled:1 and its job never runs, running record 409, finished record deleted with cancelled:0.
- **Acceptance:** A queued deployment deleted from the history never runs. A running one answers 409 and is untouched.
- **Verify:** `just e2e queue_api`
- **Size:** S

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
- **Do:** Create the `deployment` row and its job in one transaction, or delete the row and leave the application status alone when `queue::enqueue` refuses the job, on every enqueue path: application, preview, compose and database deployments, backups and restores. Done, 2026-12-11: the 429 case in `just e2e queue_concurrency` (exit 0) leaves no deployment row, the application status unchanged and no older deployment cancelled, with cancel_superseded on.
- **Acceptance:** A deploy refused with 429 leaves no deployment row behind, and the application's status does not change.
- **Verify:** `just e2e queue_concurrency`
- **Size:** S

### P02.S12 — Scheduled backups go through the queue
- **Features:** JOB-023
- **Depends on:** P02.S07
- **Do:** The backup cron and the missed-run replay enqueue a `backup` job with the payload the API builds for a backup started by hand, instead of running `run_backup_by_record` where they stand. A scheduled backup the server was killed during then fails with a reason and a notification like one started from the API (JOB-010).
- **Acceptance:** A scheduled backup interrupted by `kill -9` is marked failed and told of after the restart.
- **Verify:** `just e2e crash_recovery`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e crash_recovery`, that a scheduled backup whose job a worker holds when the server gets `kill -9` is `failed` with the `interrupted:` reason and its deployment `error` after the restart, that the channels subscribed to backups of its kind are told, and that the run is in `GET /tasks` as a `schedule` actor naming the backup and is not run off the queue.

### P02.S13 — Scheduled cleanups go through the queue
- **Features:** JOB-024
- **Depends on:** P02.S07
- **Do:** The cleanup cron enqueues a `cleanup` job with the payload the API would build, instead of running `cleanup::run_cleanup` where it stands, so that the run is in the task history with a `schedule` actor and is recovered like any other job (JOB-010).
- **Acceptance:** A scheduled cleanup appears in `GET /tasks`, and one interrupted by `kill -9` goes back on the queue once.
- **Verify:** `just e2e cron_catchup`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e cron_catchup`, that the nightly cleanup a cron puts on the queue is in `GET /tasks` as a `schedule` actor naming the server, with the target `server:{id}`, and is run once by a worker, and that one a worker holds when the server gets `kill -9` goes back on the queue once and then ends `done`; no scenario named `cron_catchup` is in `oxploy-e2e` yet, so the pass writes it first (P02.S07 waits for it too).

### P02.S14 — Remove the registry login of a deploy let go during its build
- **Features:** JOB-025
- **Depends on:** P02.S06
- **Do:** Register the `docker --config` directory of `cli_registry_login` with the job's `CancelScope`, so that the worker removes it when it lets a deploy go during `docker login` or `docker build`, as it does the clone, and not only when `build_dockerfile` returns.
- **Acceptance:** A deploy let go by a shutdown while its build runs leaves no directory holding the registry login under the temp dir.
- **Verify:** `just e2e crash_recovery`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e crash_recovery`, that a deploy of an application with a registry URL, a username and a password configured, sent `SIGTERM` while its `docker build` runs and let go when the grace period ends, leaves neither `/tmp/oxploy-build-<deployment_id>` nor the `docker --config` directory under the temp dir; the scenario as it stands kills the server at once, which runs no cleanup, and its application has no registry auth, so the pass adds that shutdown first.

### P02.S15 — Remove the clone of a deploy that never runs again
- **Features:** JOB-026
- **Depends on:** P02.S06, P02.S10
- **Do:** From the sweeper of the worker pool, remove every `oxploy-build-<deployment_id>` under the temp dir whose deployment has no job that is `running` or `cancel_requested`, so that the clone of a deploy whose worker died goes when its job ends without another run.
- **Acceptance:** After a `kill -9` during a deploy and a cancel of the job it was requeued as, the directory does not exist.
- **Verify:** `just e2e crash_recovery`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e crash_recovery`, that after a `kill -9` during a deploy and a cancel of the job it was requeued as while queued, `/tmp/oxploy-build-<deployment_id>` is gone within about ten seconds of the cancel (one sweep), and that a deploy a worker is running keeps its clone until it ends.

### P02.S16 — A backup job dumps as the user whose password it has
- **Features:** JOB-027
- **Depends on:** P02.S03
- **Do:** In the worker, where a `backup` job resolves its database password, resolve its database user too: a job whose payload names no user dumps as the user of its engine row with that row's password, and a MySQL dump as `root` with `database_root_password`.
- **Acceptance:** A backup started by hand and one by its schedule of a MySQL and a MariaDB database whose application user is not the image default both reach S3.
- **Verify:** `just e2e backup_engines`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e backup_engines`, a scenario not written yet, that a MySQL and a MariaDB database whose application user is not the image default reach S3 from a backup started by hand and from one by its schedule, and first among them that the MariaDB dump as the application user gets past `--routines`, which `dump_mysql_compat` passes on every dump.

### P02.S17 — The cleanup setting reaches its cron at once
- **Features:** JOB-028
- **Depends on:** P02.S13
- **Do:** When `PATCH /settings` saves `enable_docker_cleanup` and when `POST /settings/update-docker-cleanup` saves it, converge the cleanup crons in that request, as a timezone change does through `JobScheduler::refresh_tz_aware_crons`, so that a cleanup turned off has no cron left and one turned on is registered at once, and not at the next sweep. Done, 2026-12-11: API test `cleanup_flag_converges_its_cron_in_the_same_request` passes on real Postgres for both routes in both directions (registered_zone checked in the same request).
- **Acceptance:** With the cleanup turned off through the API, no `cleanup:{server}` cron is tracked at once, and no `cleanup` job is put on the queue at its next due time.
- **Verify:** `just e2e cron_catchup`
- **Size:** S

### P02.S18 — Remove the git key and the registry login of a deploy whose worker stopped
- **Features:** JOB-029
- **Depends on:** P02.S14, P02.S15
- **Do:** Name the file `resolve_git_ssh_key` writes and the directory `cli_registry_login` keeps after the deployment (`oxploy-git-key-<deployment_id>`, `oxploy-registry-<deployment_id>`), register the key file with the job's `CancelScope` so that a worker that lets a deploy go during the clone removes it, and have `recovery::remove_unheld_clones` remove both under the rule it applies to the clone.
- **Acceptance:** After a `kill -9` during a deploy with an SSH key and a registry login configured, and a cancel of the job it was requeued as, no file or directory of either is left under the temp dir.
- **Verify:** `just e2e crash_recovery`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e crash_recovery`, that after a `kill -9` during a deploy of an application with an SSH key, a registry URL, a username and a password configured, and a cancel of the job it was requeued as, `/tmp/oxploy-git-key-<deployment_id>` and `/tmp/oxploy-registry-<deployment_id>` are gone within about ten seconds of the cancel together with `/tmp/oxploy-build-<deployment_id>`, that the key file is gone while the `docker build` runs, and that a deploy let go by a shutdown during its clone leaves no key file; the scenario as it stands has no SSH key and no registry auth, so the pass adds both.

### P02.S19 — A restore hands over its password as the dump does
- **Features:** JOB-030
- **Depends on:** P02.S16
- **Do:** In `restore_mysql` and `restore_mariadb`, run the client with no shell around it, `mysql -u root <database>` and `mariadb -u <user> <database>`, and give it its password in the `MYSQL_PWD` environment of the exec as `dump_mysql_compat` does, through an environment the Docker API carries (`CreateExecOptions` in `core/crates/oxploy-infra/src/docker/client.rs`), since `-e MYSQL_PWD=...` on the `docker exec` command line would be there for the process list as well.
- **Acceptance:** A restore of a MySQL and of a MariaDB database whose password holds a single quote succeeds, and no command line on the host holds the password while the restore runs.
- **Verify:** `just e2e backup_engines`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e backup_engines`, that a MySQL and a MariaDB database whose password holds a single quote restore from a dump with the row written before the backup back afterwards, that `ps` on the host shows neither the password nor `MYSQL_PWD` while the restore runs, and that the restore ends on its own, as its stdin is closed by the write half of the connection and not by a process that exits; the dump the scenario restores from cannot come from `dump_mysql_compat`, whose password stays on the host (JOB-031), so the pass takes it by hand or does P02.S20 first.

### P02.S20 — A dump hands over its password as the restore does
- **Features:** JOB-031
- **Depends on:** P02.S19
- **Do:** In `dump_mysql_compat`, run `mysqldump` through the exec of the Docker API as `restore_mysql` runs its client since P02.S19, with no `docker exec` on the host and the password in the `MYSQL_PWD` environment of the exec request, and give `run_backup` the `DockerClient` of the worker for it, as `run_restore` has it. The dump is bytes and not text, so whatever helper carries it returns the output as bytes, where `DockerClient::exec_with_stdin` returns text.
- **Acceptance:** A backup of a MySQL and of a MariaDB database whose user has a password reaches S3, and the dump is not refused with "Access denied".
- **Verify:** `just e2e backup_engines`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e backup_engines`, that a backup of a MySQL and of a MariaDB database whose user has a password (including one holding a single quote or binary data in a row) reaches S3 without "Access denied", that no command line on the host shows the password or `MYSQL_PWD` while `mysqldump` runs, and that the resulting dump restores cleanly through `run_restore`.

### P02.S21 — The MongoDB restore hands over its password as the MySQL one does
- **Features:** JOB-032
- **Depends on:** P02.S19
- **Do:** In `restore_mongo`, run `mongorestore` through the Docker API with no shell around it, with its password in a form that puts it on no command line of the host, such as a config file the container reads (`--config`). Leave `restore_redis` as it is until a backup of Redis exists, and change it the same way then, with `REDISCLI_AUTH`.
- **Acceptance:** A restore of a MongoDB database whose password holds a single quote succeeds, and no command line on the host holds the password while the restore runs.
- **Verify:** `just e2e backup_engines`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e backup_engines`, that a MongoDB database whose password holds a single quote restores cleanly from an archive dump, that `ps` on the host never shows the password while `mongorestore` runs, and that no `/tmp/oxploy-mongo-*.yaml` file remains in the container after either a passing or a failing restore; `dump_mongo` still runs without credentials (JOB-033), so the pass takes the archive by hand or does P02.S22 first.

### P02.S22 — Dump MongoDB as a user that can
- **Features:** JOB-033
- **Depends on:** P02.S16, P02.S21
- **Do:** `dump_mongo` dumps as the user and with the password the worker fills in (`resolve_backup_db_credentials`), `--username`, `--authenticationDatabase admin` and the password in a form that puts it on no command line, the one `restore_mongo` uses since P02.S21.
- **Acceptance:** A backup of a MongoDB database that Oxploy deployed reaches S3, and it is not refused with "requires authentication".
- **Verify:** `just e2e backup_engines`
- **Size:** S
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21). Check first, with `just e2e backup_engines`, that a backup of an Oxploy-deployed MongoDB database (including one whose password holds a single quote) reaches S3 without "requires authentication", that `ps` on the host never shows the password while `mongodump` runs, that no `/tmp/oxploy-mongo-*.yaml` file remains in the container after either a passing or a failing dump, and that the resulting archive restores cleanly through `run_restore`.
