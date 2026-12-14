# Next batch: what to do after the foundation pass

Written 11 December 2026, at commit `39a64b93` on `verify/first-pass`.
This is a handoff, not a promise: it records the state, the next order of work,
and the traps that cost this pass time.

## Where the foundation stands

- Full workspace suite, on the real test Postgres and with Docker on the test bed:
  **2870 passed, 0 failed, 9 ignored**. Log: `/tmp/opencode/reports/verify-suite4.log`,
  and the PR's `pr-checks.log` for the console run.
- Plan check: **438 steps, 907 features, 0 errors, 0 warnings**.
- Features: **245 ✅ (27%), 545 🟡, 117 ❌**. Steps: 46 done, 318 implemented,
  25 ready, 39 waiting, 10 blocked. This pass fixed the foundation; it did not
  verify the 318.
- E2E on the Docker test bed, fresh VM: `app_image_deploy`,
  `app_git_dockerfile`, `compose_raw_with_domain`, `db_postgres_persistence`
  (deploy step only) and the lifecycle checks pass. `just e2e smoke` reaches
  **22 passed, 0 failed, 1 known bug** and then aborts at the managed-Postgres
  step.

## 1. Managed Postgres on the E2E stack — fixed 2026-12-11

`just e2e smoke` and `just e2e db_postgres_persistence` both stopped at
`no container named pg1 is running`. The job row, not the server log, held the
reason: `Docker responded with status code 400: Interval in Healthcheck cannot
be less than 1ms`. Bollard passes `HealthConfig` durations to the Docker API in
nanoseconds, and `db_deploy.rs` wrote five seconds as `5_000` (five
microseconds), so Docker refused every database container. Fixed in
`aca66df6`: the interval, timeout and start period are now written in
nanoseconds, with a unit test that pins the floor. A second layer showed once the
container was created: a database with no stored config still passed
`-c config_file=/etc/postgresql/postgresql.conf`, and Postgres stopped because
the file was not mounted. `238c2a15` passes the config arguments only when the
file is mounted. The old notes below are kept for the next failure of this kind:

1. Whether the `database_deploy` job is claimed and what it reports: query the
   `job` table in the E2E Postgres, or read the full server log from the kept
   work dir (run with `OXPLOY_E2E_KEEP_WORK_DIR=1`, then `tb ssh`).
2. `core/crates/oxploy-jobs/src/db_deploy.rs`: the deploy path after the
   sealed-environment change (`append_extra_env` now returns a result).
3. The two stale 200-vs-202 assertions in `db_postgres_persistence.rs` and
   `backup_restore_postgres.rs` are already fixed to accept 202.

Acceptance: `just e2e db_postgres_persistence`, `just e2e backup_restore_postgres`
and the database section of `just e2e smoke` pass, including data surviving a
rebuild and a restore.

## 2. P04.S01: CPU and memory limits

The smoke reports `BUG CPU and memory limits are never applied` (P04.S01). The
E2E scenario `app_limits_applied` waits for P04.S01; make the saved limits reach
the Swarm service's task and the check pass.

## 3. P18.S09: the advisory backlog

`cargo deny check` / `cargo audit` currently fail with 15 vulnerabilities and
two unmaintained crates. The exact list is in
`/tmp/opencode/reports/E-ci.md`:

- `russh` 0.60.3 -> >= 0.65.0 (four advisories; the AWS SDK set is pinned against
  0.60.3, so this is a code change, not a lockfile bump)
- `lettre` 0.11.24 -> >= 0.11.26 (five)
- `serde_json` 1.0.154 -> >= 1.0.157 (three)
- `curve25519-dalek` 4.1.3 and 5.0.0-pre.6 -> >= 5.1.0 (RUSTSEC-2026-0620)
- `libsqlite3-sys` 0.30.1 -> >= 0.39.0, or out of the lock
- `chrono` 0.4.45 / `chrono-tz` 0.10.4: unmaintained, no fixed release; a
  written ignore-with-reason or a replacement decision is needed.

MPL-2.0 is now allowed (D-22), so the licence job passes. Do not re-add
advisory ignores without a reason.

## 4. The verification pass, in plan order

Take `python3 scripts/next_steps.py --implemented` (318 steps). For each step:
its failing test from the **Acceptance** line, its **Verify** command on the real
thing, a fix where it fails, the feature row ✅, the Implemented line removed,
and `python3 scripts/check_plan.py --write` in the same commit.

Order: P01, P02, P04, P05, then the rest of P02-P16, then P17. The suite is
green, so database tests run; the test bed is where deploys and containers are
proven.

## 5. The remaining ready work

- P17: S16-S28 (the 25 ready steps are P17.S16-S28, P18.S01-S09, P19.S02-S04,
  P22.S06). S12 and S13 have Playwright specs; run them on the E2E stack.
- P18 release steps after the verification pass.
- P19/P22 only after that.

## Traps that cost time this pass

- **The shared cargo target dir.** Several worktrees building into
  `~/.cache/cargo-target` can reuse another worktree's artifact (Cargo's
  fingerprint does not include the path). Use a private `CARGO_TARGET_DIR` per
  worker, or `touch` the sources before building, and take `flock
  /tmp/oxploy-cargo.lock` around every cargo command when more than one agent
  builds.
- **One cargo command at a time**; `-j 4`; the machine has 11 GB RAM and no
  swap. Delete a private target dir when a run is accepted.
- **The test bed.** `tb start` (up in ~60 s), `tb reset` for a fresh VM,
  `tb stop` when done. `tb smoke` is stale: it calls the smoke
  script P01.S07 deleted. Use `just e2e ...` with
  `OXPLOY_E2E_SSH="$(tb status | sed -n 's/^SSH=//p')"`, and
  `OXPLOY_E2E_KEEP_WORK_DIR=1` when a run fails.
- `just` is not on PATH here: use
  `/home/axent/.local/share/mise/installs/just/1.58.0/just`.
- The CLI logs to stderr so `oxploy setup-token` prints only the token; the E2E
  reads the last stdout line. Do not move the logs back to stdout.

## Branch cleanup after the PR is merged

The local worktree branches merged into `verify/first-pass` are safe to delete
once the PR is in `master`:

```bash
git checkout master && git pull
git branch --merged master | grep -E '^(fix/|p17/)' | xargs -r git branch -d
git branch -d verify/first-pass
```

On the fork `hmziqagent/oxploy`, `p00/repo-reset` and
`reset/plan-and-showstoppers` are already merged; delete them after the new PR
lands. `implementation` is **not** merged: keep it. The owner's `origin` is
read-only from this machine, so its merged `reset/plan-and-showstoppers` can
only be deleted by someone with write access.
