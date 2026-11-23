# P01 — Test harness

**Depends on:** P00

**Goal:** make "it works" something a machine proves on real Docker and real Postgres.

**Why this comes so early:** the repo has 2,487 Rust tests, yet earlier audits still found broken core flows, including deployed apps that could not be routed. Most tests check request parsing and run on SQLite. The gap is end-to-end proof, not test count.

**Done means:** `just e2e` runs the scenarios below against a throwaway Docker-in-Docker host, and CI runs them on every PR.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| TST-001 | Router and domain unit tests | O | ✅ | 2,487 tests in `core/crates`; see [evidence](../status/evidence.md) | — |
| TST-002 | Provider tests against fake HTTP servers | O | ✅ | `core/crates/oxploy-providers/tests/client_github.rs`, `core/crates/oxploy-providers/tests/webhook_github.rs` | — |
| TST-003 | Integration tests run on real Postgres | O | ✅ | `oxploy-test-support` defaults to Postgres (one testcontainer per test binary, one schema per test, `OXPLOY_TEST_DATABASE_URL` override); SQLite helpers and the `test-sqlite` feature are gone — a grep over `core/crates` finds SQLite only in the LibSQL backup/restore product code and in history comments. Re-proven on HEAD (2026-11-18, after the P00 final-audit commits) against the local real Postgres 16.4: `cargo test -p oxploy-test-support` 37 (35+2), `-p oxploy-infra` 121+3+1 ignored, `-p oxploy-api` 1185 across 16 binaries, `-p oxploy-jobs` 181+3 ignored, all green with no `/var/run/docker.sock` on the machine — so `AppState::new_test` is daemon-free in practice — and the three tests previously blocked by SQLite still run (compose create/find, domain listing, compose `project_id` filter). The default testcontainers path and a CI run are split to TST-011 / P01.S06 (blocked on Docker and push access). Round-2 honesty re-audit (2026-11-19): the whole Postgres-backed suite re-ran green against the shared 127.0.0.1:55432 server with still no Docker socket — `cargo test -p oxploy-test-support` 37 (35+2), `-p oxploy-infra` 131 lib + 3 + 1 passed/1 ignored (the lib has grown via the final-audit commits since the 121 above), `-p oxploy-jobs` 186 + 3 ignored (was 181), and `-p oxploy-api` 1254 across 20 cargo binaries (1060 lib + all 18 integration files, each run individually, + doc; the 2026-11-18 count of 1185/16 was 14 integration files + lib + doc — the dated claim is exact for its tree); the SQLite grep still finds SQLite only in the LibSQL backup/restore product code and comments (`KACHE_BLAZE=false` throughout) | — |
| TST-004 | Migrations tested on Postgres in CI | O | 🟡 | `migration_schema_tests.rs` runs every migration up, then all the way down and up (`Migrator::refresh`), and compares all 68 entities with the live schema in both directions, plus the master-upgrade test added by the P00.S04 audit. Re-proven on real Postgres on HEAD (2026-11-18): 2/2 green with all 68 entity files listed in `entity_columns!`, and a deliberate `project.drift_probe` entity column (no migration) reddened both tests with "entity column project.drift_probe has no live counterpart", then was reverted. Locally complete; only the CI execution remains, and it waits on P01.S06 (push access) | P01.S06 |
| TST-005 | E2E runner on Docker-in-Docker | O | ❌ | Only a throwaway smoke script exists: `scripts/smoke.sh` | P01.S02 |
| TST-006 | Core E2E scenario suite | O | ❌ | Scenarios are listed under P01.S03 | P01.S03 |
| TST-007 | Two-node E2E for remote servers | O | ❌ | Needed to prove P03; nothing exists | P01.S04 |
| TST-008 | Admin to API contract tests | O | 🟡 | One guard exists: `admin/tests/settings-routes-guard.test.ts` | P16.S02 |
| TST-009 | Plan coverage check | O | ✅ | `scripts/check_plan.py` | — |
| TST-010 | Admin browser tests | O | 🟡 | 8 specs in `admin/e2e/auth.spec.ts` and siblings; not run in CI | P01.S05 |
| TST-011 | Testcontainers default path, and the Postgres suites in CI | O | ❌ | The default testcontainers provisioning (no `OXPLOY_TEST_DATABASE_URL` override) needs a Docker daemon, and a CI run needs push access (REP-022) — neither exists on the authoring machine; the URL-override path against real Postgres is the proven one (TST-003) | P01.S06 |

## Steps

### P01.S01 — Run integration tests on real Postgres
- **Features:** TST-003
- **Depends on:** P00.S01
- **Files:** `core/crates/oxploy-test-support/src/db.rs`, `core/crates/oxploy-test-support/src/containers.rs`
- **Do:** Make `AppState::new_test` work without a Docker daemon: `core/crates/oxploy-api/src/state.rs:84` panics, which fails 54 tests on any machine with no `/var/run/docker.sock`. Default the test database to Postgres through testcontainers, with one shared container per test binary and one schema per test. Remove the `test-sqlite` feature from `core/crates/oxploy-infra/Cargo.toml` once nothing needs it. Add a test that runs every migration up and down on an empty database, then compares entities with the live schema.
- **Acceptance:** No test uses SQLite. A column added to an entity without a migration fails the schema test.
- **Verify:** `cd core && cargo test --workspace`, and a deliberate entity drift goes red.
- **Size:** L

### P01.S02 — Build the E2E runner
- **Features:** TST-005
- **Depends on:** P01.S01
- **Refs:** `scripts/smoke.sh`
- **Do:** Add an `oxploy-e2e` test crate and a `just e2e` recipe. It starts `docker:dind`, Postgres, an S3 server and a local webhook sink. Note that `minio/minio` no longer pulls from Docker Hub; `scripts/smoke.sh` uses `chrislusf/seaweedfs`. The runner boots the real `oxploy` binary against them, creates an admin, and exposes a small typed API client. Each scenario gets a clean environment. Failed runs dump server logs and `docker service ps`. Nothing touches the host Docker daemon. Port the checks in `scripts/smoke.sh`, then delete it.
- **Acceptance:** `just e2e smoke` passes on a clean machine with only Docker installed. Containers are removed afterwards, even on failure.
- **Verify:** `just e2e smoke && docker ps -a | grep -c oxploy-e2e` prints 0.
- **Size:** L

### P01.S03 — Write the core scenarios
- **Features:** TST-006
- **Depends on:** P01.S02
- **Do:** Implement these scenarios. Later plans add to them; a feature is not ✅ until its scenario passes.
- **Acceptance:** All scenarios that do not depend on unbuilt features pass in CI. The rest exist and are marked ignored, each naming the step that enables it.
- **Verify:** `just e2e`
- **Size:** L

| Scenario | Proves |
|---|---|
| `app_image_deploy` | Docker image app deploys, gets a domain, and answers through the proxy |
| `app_git_dockerfile` | Public Git repo with a Dockerfile builds and serves |
| `app_git_nixpacks` | Same repo without a Dockerfile, using Nixpacks |
| `app_redeploy_zero_downtime` | A request loop sees no failures during a redeploy |
| `app_limits_applied` | CPU and memory limits appear on the running task |
| `app_stop_start_delete` | Lifecycle works and delete leaves no Docker objects |
| `compose_raw_with_domain` | Raw compose deploys and routes |
| `db_postgres_persistence` | Data survives a redeploy |
| `backup_restore_postgres` | Backup to MinIO, drop data, restore, data is back |
| `notification_on_deploy` | A deploy reaches the webhook sink |
| `crash_recovery` | Killing the server mid-deploy leaves no stuck state and the queue resumes |
| `rbac_denied` | A restricted member gets 403 on another project |

### P01.S04 — Two-node topology
- **Features:** TST-007
- **Depends on:** P01.S02
- **Do:** Add a second dind container running `sshd` with a generated key, reachable only on the test network. Register it as a remote server through the API. Provide assertions that inspect each node's Docker directly, so a test can prove where a container actually landed.
- **Acceptance:** A helper can assert "this service exists on node B and not on node A".
- **Verify:** `just e2e two_node_smoke`
- **Size:** M

### P01.S05 — Run browser tests in CI
- **Features:** TST-010
- **Depends on:** P01.S02
- **Do:** Trim the Playwright specs to one happy-path smoke per page group and run them against the E2E stack. Keep this suite small on purpose: the frontend is meant to stay simple.
- **Acceptance:** The specs run in CI in under 5 minutes.
- **Verify:** `cd admin && bunx playwright test`
- **Size:** S

### P01.S06 — Prove the testcontainers default path and the CI Postgres run
- **Features:** TST-004, TST-011
- **Depends on:** P01.S01
- **Do:** Blocked on owner access. With a Docker daemon: run the DB-backed suites through the default testcontainers provisioning with `OXPLOY_TEST_DATABASE_URL` unset, proving the default path end to end. With push access: land the branch, let CI run `cargo test --workspace` on Postgres, and record the green run. Split out of P01.S01 (the P00.S10 precedent): everything locally provable was proven on the real local Postgres and lives in TST-003.
- **Acceptance:** The suites pass with no `OXPLOY_TEST_DATABASE_URL` override, and a CI run of the Postgres suites is green.
- **Verify:** CI job logs for `cargo test --workspace`, plus a local run with the override unset.
- **Size:** S
- **Blocked:** docker: the testcontainers default path needs a Docker daemon. push: the CI run needs write access to the origin repo (REP-022)
