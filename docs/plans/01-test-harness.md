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
| TST-005 | E2E runner on Docker-in-Docker | O | 🟡 | The runner exists: `core/crates/oxploy-e2e` and a `just e2e` recipe. It ran on the Docker test bed (software-emulated VM), through `just e2e` with `OXPLOY_E2E_SSH`: `just e2e doctor` passed (10 checks in 95 s), and `just e2e smoke` ran every check of `scripts/smoke.sh` in 14 min 53 s with 45 passed, 1 failed and 5 known bugs; after each run `docker ps -a` listed no `oxploy-e2e` container, also after the failed run. The one failure was in the runner, not the product: `GET /backups/{id}/files` answers `files` and the client expected a page. That is fixed and held by a unit test, but the fixed runner has not run on Docker again because the test bed went down. So the acceptance, `just e2e smoke` passing, is not proven: that is TST-012. Without a daemon: `cargo test -p oxploy-e2e` passes 45 tests and ignores the one that needs Docker | P01.S07 |
| TST-006 | Core E2E scenario suite | O | 🟡 | The suite is built and passes on the Docker test bed; what is missing is the acceptance's `in CI`, which is P01.S09 (TST-014), blocked on push. The twelve scenarios of P01.S03 exist, one file each under `core/crates/oxploy-e2e/src/scenarios`, registered in the order of the step's table. Two tests hold the registry to the plan: the names, the order and the "Proves" text equal the table, and each scenario that waits names a step whose section names the scenario back (`cargo test -p oxploy-e2e`: 70 passed, 0 failed, 1 ignored, no Docker needed). Eight pass in three runs of `just e2e` through `OXPLOY_E2E_SSH` on the Docker test bed (software-emulated VM), 2026-11-23 and 2026-11-24, all exit 0 (34 min 6 s, 35 min 17 s, and 32 min 48 s on this commit's tree), each scenario in its own clean environment. The counts were the same in all three; of the last: `app_image_deploy` 14 checks in 104 s, `app_git_dockerfile` 12 in 108 s, `app_redeploy_zero_downtime` 13 in 110 s (411 of 411 requests answered 200 during the redeploy), `app_stop_start_delete` 19 in 124 s, `compose_raw_with_domain` 12 in 106 s, `db_postgres_persistence` 16 in 163 s, `backup_restore_postgres` 19 in 175 s (to the harness's SeaweedFS over S3, not to MinIO), `notification_on_deploy` 14 in 98 s. All three also had `doctor` at 10 and `smoke` at 46 passed with its 5 known bugs, 0 FAIL and 0 ABORT lines, 10 teardowns that each removed their 3 containers, and 0 oxploy-e2e containers on the daemon afterwards. The other four exist with every check written and print `IGNORED, waits for <step>`: `app_limits_applied` for P04.S01, `app_git_nixpacks` for P05.S01, `crash_recovery` for P02.S06, `rbac_denied` for P14.S01. Run once with `just e2e --ignored` on the same day, each fails only on what its step builds: limits 10 passed and 2 failed (the running task has no limits, and the application's answer carries neither saved limit, RUN-037), nixpacks 9 and 3 (`failed to execute nixpacks: No such file or directory`), crash 17 and 2 (every check up to the restart passes; the interrupted deploy ends `cancelled` and the first page still serves), rbac 10 and 5 (the permissions request answers 422, and the member reads the other project and its application with 200). Not done: the acceptance's `in CI`. No CI run exists, because the `e2e` job in `.github/workflows/ci.yml` has never run and a run needs push access; that is TST-014 in P01.S09. The four waiting scenarios have never passed, and will not until their steps land. | P01.S09 |
| TST-007 | Two-node E2E for remote servers | O | ✅ | The harness has the topology, and `two_node_smoke` is the scenario that proves it. A scenario registered with `Scenario::two_nodes` gets a second Docker-in-Docker container, node B, that also runs `sshd`: it is on one network of the run's own, `oxploy-e2e-<run id>`, and on no other, and it publishes no port, so that network is the only place it answers. Its image, `oxploy-e2e/dind-sshd:29-dind`, is the Docker-in-Docker image with OpenSSH's server added, which the daemon builds the first time it is needed, and its `sshd` makes itself a host key when it starts. Before the scenario starts the runner registers node B through the API: the server generates a key pair, the public half goes into node B's `authorized_keys`, and the server's row for node B carries the key's id. `Env::assert_only_on(needle, node)` asks each node's own daemon and records "`needle` exists on node B and not on node A", and says what each node holds when it is not so; `Env::where_is` is the lookup and `Env::node` the daemon behind it. On the Docker test bed (software-emulated VM), through `just e2e` with `OXPLOY_E2E_SSH`, 2026-11-24: `just e2e two_node_smoke` exits 0 with `25 passed, 0 failed, 4 known bugs`, three times: in 142 s, in 138 s after the image had been removed so that the run built it, and in 151 s on this commit's tree. The acceptance is the line `oxploy-seed exists on node B and not on node A`, for a service the harness started on node B through node B's own daemon. With it: `the service's task container is on node B`; `oxploy-localapp exists on node A and not on node B`, for an application the product deployed locally; and `the helper refuses a service that is on node A when it is asked for node B`. Node B publishes no port, is on the test network alone, and its daemon and its `sshd` answer there; the server makes an organization, generates the key, registers node B and tests the connection to it. Teardown removed 4 containers and 1 network, and a run made to fail at its first product step left 0 containers and 0 networks with the run's label on the daemon. `just e2e doctor` on the same tree still passes its 10 checks in 95 s (3 containers). Without Docker, `cargo test -p oxploy-e2e` passes 88 tests and ignores 1: the acceptance is a unit test of the helper, and with the helper made to answer yes to everything it fails. The 4 known bugs are the product's and are rows now: EXE-020, EXE-019 and EXE-012 under P03.S01, and EXE-002 under P03.S02. Not proven anywhere but the test bed: a CI run is TST-014 | — |
| TST-008 | Admin to API contract tests | O | 🟡 | One guard exists: `admin/tests/settings-routes-guard.test.ts` | P16.S02 |
| TST-009 | Plan coverage check | O | ✅ | `scripts/check_plan.py` | — |
| TST-010 | Admin browser tests | O | 🟡 | The suite is nine specs in `admin/e2e`, one happy-path smoke per page group: auth, dashboard, projects, applications, compose, databases, docker, monitoring and settings, each named for the word a step of P17 selects it by. What the eight files held beyond that is gone: a developer's own project and its ids, and tests that passed without asserting when that project was missing. The specs run against the E2E stack: `cd admin && bunx playwright test` starts one as its web server, through `just e2e --stack`, reads the line the runner prints when the stack is ready, signs the admin in once, and has five minutes. Before this step the suite could not start: `cd admin && bun x playwright test` at `ea092e0` exits 1 with `Timed out waiting 15000ms from config.webServer`, because the config waited for port 5178 and Vite listens on 5173 (`bunx` on that machine is a symlink this user cannot run, so `bun x` ran, which is the same command). What ran: the stack mode by hand on the Docker test bed (software-emulated VM), through the bed's SSH prefix, with its ready line and 15 checks passed; once it held for 899 s until its standard input closed, then removed its 3 containers and exited 0, and `docker ps -a --filter label=oxploy-e2e.run` listed nothing. The recipe's remote branch on this machine, through a stand-in for the SSH prefix: both binaries and the 99 files of the built SPA arrived identical, and the runner started with its settings. The suite through Playwright's own wiring, with a stand-in where the stack needs Docker, against the product running on this machine with a private Postgres: Playwright read the ready line, the 9 tests that need no Docker passed in 11.7 s (the sign-in and eight specs; the ninth needs Docker), it waited for the stand-in's teardown after its signal, and it exited 0. With all ten tests: 9 pass in 20.6 s, and the one that fails is the Docker page's container list. On a machine with no Docker at all, the real command fails at Docker, in the runner's own words. The stand-ins were written for those runs and are not in the repository. Not done: a green run of the real command against the E2E stack, and a CI run. The specs have never run against a stack: their first run found the built admin SPA blank (UI-024, fixed here), and the test bed went down at about 04:39 UTC on 2026-11-24, before a second run. The `browser` job in `.github/workflows/ci.yml` is written: it installs Chromium, builds and pulls before the clock starts, and caps the step with the specs at five minutes. It has never run. Both are P01.S10 | P01.S10 |
| TST-011 | Testcontainers default path, and the Postgres suites in CI | O | ❌ | The default testcontainers provisioning (no `OXPLOY_TEST_DATABASE_URL` override) needs a Docker daemon, and a CI run needs push access (REP-022) — neither exists on the authoring machine; the URL-override path against real Postgres is the proven one (TST-003) | P01.S06 |
| TST-012 | E2E runner passes on the Docker test bed | O | ❌ | `just e2e smoke` has not passed end to end on the final runner. The last run on the test bed (software-emulated VM) was before the fix for the backup file list, and the failure-path test in `core/crates/oxploy-e2e/tests/teardown.rs` has never run against a daemon. `scripts/smoke.sh` is deleted only after that green run (TST-005) | P01.S07 |
| TST-013 | The E2E runner's two lint allowances are gone | O | ✅ | Both findings are fixed in code and `core/crates` counts 241 `allow`/`expect` attributes again; the baseline in `core/crates/oxploy-api/tests/toolchain_tests.rs` is untouched at 241. Red first, on the tree before the change, through `~/.local/share/oxploy-sweep/cx`, the pinned-toolchain cargo wrapper: `test -p oxploy-api --test toolchain_tests` failed 1 of 6, `no_allow_attributes_were_added_by_the_toolchain_bump` counting 243 against 241; and with the two attributes deleted and nothing else changed, `clippy -p oxploy-e2e --all-targets -- -D warnings` exited 101 with four errors, two `needless_pass_by_value` on the two values of `Checks::eq` in `core/crates/oxploy-e2e/src/checks.rs` and two `literal_string_with_formatting_args`, one for each copy of `db.adminCommand({listDatabases:1})` in `database_credentials`. The fix: `Checks::eq` and `Env::eq` take `actual: &T` and `expected: &T` (`T: PartialEq + Display + ?Sized`, so a `str` is compared too); 46 of the 79 calls now pass a reference where they passed a value, and the other 33 already passed a `&str`. The MongoDB command is one module constant, `LIST_DATABASES`, with the same bytes as before, which both checks pass by name. `oxploy-e2e` carries no `allow` or `expect` attribute now. Green after, the same wrapper: the step's Verify, `test -p oxploy-api --test toolchain_tests`, 6 passed and 0 failed; `clippy -p oxploy-e2e --all-targets -- -D warnings` exit 0; `fmt -p oxploy-e2e -- --check` exit 0; `test -p oxploy-e2e` 96 passed (94 in the library, 2 in the binary), 0 failed and 1 ignored, the one that needs Docker, with `eq_prints_pass_or_fail_and_remembers_the_failures` printing the same two lines; and a grep for `#[allow(` and `#[expect(` over the `.rs` files of `core/crates` counts 241. On the Docker test bed (software-emulated VM), 2026-11-24, `just e2e smoke` through `OXPLOY_E2E_SSH`, on this change: exit 0 with `46 passed, 0 failed, 5 known bugs` in 962 s (17 min 17 s for the recipe, with the build and the copy of both binaries), among them `MongoDB accepts its password` and `MongoDB refuses a client with no password`, which run `LIST_DATABASES`; its teardown removed its 3 containers, and the daemon holds 0 containers and 0 networks with the run's label afterwards. Not run: the other fourteen scenarios on Docker (they compile and lint, but only `smoke` was run), `cargo test --workspace` and `cargo clippy --workspace` (the sweep runs them after this step), and CI | — |
| TST-014 | The E2E suite runs in CI on every pull request | O | ❌ | The `e2e` job in `.github/workflows/ci.yml` installs `just` and runs `just e2e`. It was written in P01.S03 and has never run: a CI run needs push access (REP-022). The same run is what TST-006 is still missing. What the scenarios do on the Docker test bed (software-emulated VM) is in the TST-006 row | P01.S09 |
| TST-015 | The browser suite is green against the E2E stack and in CI | O | ❌ | `cd admin && bunx playwright test` has never run against a stack: the specs were debugged against the product on the machine that wrote them, and the Docker test bed went down before they ran on it (TST-010). The `browser` job in `.github/workflows/ci.yml` has never run either: a CI run needs push access (REP-022) | P01.S10 |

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
- **Blocked:** docker: the test bed went down after the first runs, so `just e2e smoke` has not passed on the final runner; that run is P01.S07

### P01.S03 — Write the core scenarios
- **Features:** TST-006
- **Depends on:** P01.S02
- **Do:** Implement these scenarios. Later plans add to them; a feature is not ✅ until its scenario passes.
- **Acceptance:** All scenarios that do not depend on unbuilt features pass in CI. The rest exist and are marked ignored, each naming the step that enables it.
- **Verify:** `just e2e`
- **Size:** L
- **Blocked:** push: a CI run of `just e2e` needs write access to the origin repo (REP-022); that half of the acceptance is P01.S09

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
- **Blocked:** push: the CI run needs write access to the origin repo (REP-022); that half of the acceptance is P01.S10
- **Blocked:** docker: the test bed went down at about 04:39 UTC on 2026-11-24 (`tb status` printed `testbed=down` and `docker=down` from 04:45 UTC), before the specs had run against a stack; bringing it up is the owner's decision. That run is P01.S10

### P01.S06 — Prove the testcontainers default path and the CI Postgres run
- **Features:** TST-004, TST-011
- **Depends on:** P01.S01
- **Do:** Blocked on owner access. With a Docker daemon: run the DB-backed suites through the default testcontainers provisioning with `OXPLOY_TEST_DATABASE_URL` unset, proving the default path end to end. With push access: land the branch, let CI run `cargo test --workspace` on Postgres, and record the green run. Split out of P01.S01 (the P00.S10 precedent): everything locally provable was proven on the real local Postgres and lives in TST-003.
- **Acceptance:** The suites pass with no `OXPLOY_TEST_DATABASE_URL` override, and a CI run of the Postgres suites is green.
- **Verify:** CI job logs for `cargo test --workspace`, plus a local run with the override unset.
- **Size:** S
- **Blocked:** push: the CI run needs write access to the origin repo (REP-022)

### P01.S07 — Prove the E2E runner on the Docker test bed
- **Features:** TST-005, TST-012
- **Depends on:** P01.S02
- **Files:** `core/crates/oxploy-e2e/src/scenarios/smoke.rs`, `core/crates/oxploy-e2e/tests/teardown.rs`, `scripts/smoke.sh`
- **Do:** Split out of P01.S02, which ran out of Docker: the test bed went down after its first runs. With the Docker test bed up, run `just e2e smoke` on the final runner and record its line. Run the failure path too, `cargo test -p oxploy-e2e --test teardown -- --ignored`, and confirm the daemon holds no `oxploy-e2e` container after a passing and after a failing run. Then delete `scripts/smoke.sh`: it stayed only because it was the end-to-end check that was proven, and move every reference to `just e2e smoke`.
- **Acceptance:** `just e2e smoke` passes on a clean machine with only Docker installed. Containers are removed afterwards, after a passing run and after a failing one.
- **Verify:** `just e2e smoke && docker ps -a | grep -c oxploy-e2e` prints 0, and `cd core && cargo test -p oxploy-e2e --test teardown -- --ignored` passes.
- **Size:** S
- **Blocked:** docker: the test bed is down (`tb status` printed `docker=down` from 2026-11-23 15:40); bringing it up is the owner's decision

### P01.S08 — Remove the E2E runner's two lint allowances
- **Features:** TST-013
- **Depends on:** P01.S02
- **Files:** `core/crates/oxploy-e2e/src/checks.rs`, `core/crates/oxploy-e2e/src/scenarios/smoke.rs`
- **Do:** Fix both findings in code so the two `#[allow(...)]` attributes go away: `Checks::eq` can take its two values by reference, and the MongoDB shell command in `database_credentials` can be written so it no longer reads as a format string. The baseline in `toolchain_tests.rs` stays at 241; P00.S13 says it may not grow. This needs no Docker.
- **Acceptance:** `core/crates` counts 241 `allow`/`expect` attributes again, and `cd core && cargo clippy -p oxploy-e2e --all-targets -- -D warnings` is clean.
- **Verify:** `cd core && cargo test -p oxploy-api --test toolchain_tests`
- **Size:** S

### P01.S09 — Prove the suite in CI
- **Features:** TST-006, TST-014
- **Depends on:** P01.S03, P01.S07
- **Files:** `.github/workflows/ci.yml`
- **Do:** Blocked on owner access. With push access, open a pull request and let the `e2e` job run `just e2e` on a GitHub runner: it builds the two binaries, and every scenario brings up its own throwaway Docker-in-Docker host. Record the green run here. If the runner lacks something the runner needs, fix the job, never a scenario. Split out of P01.S03, which ran out of push access, as P01.S07 was split out of P01.S02: the job was written there and could not be executed. P01.S03's acceptance says the scenarios pass `in CI`, so TST-006 stays 🟡 until this run is green. Everything that needs no push access is proven on the Docker test bed (software-emulated VM) and written in the TST-006 row.
- **Acceptance:** A CI run of `just e2e` on a pull request is green: the eight runnable scenarios of P01.S03 pass, and the four that wait are printed as IGNORED, each with the step it waits for.
- **Verify:** The log of the `e2e` job on a pull request
- **Size:** S
- **Blocked:** push: the CI run needs write access to the origin repo (REP-022)

### P01.S10 — Prove the browser suite on the E2E stack and in CI
- **Features:** TST-010, TST-015, UI-024
- **Depends on:** P01.S05
- **Do:** Blocked on owner access, and split out of P01.S05 as P01.S07 was split out of P01.S02. With the Docker test bed up, run `cd admin && bunx playwright test` against it: `OXPLOY_E2E_SSH` set to the bed's SSH prefix, as for `just e2e`, and `OXPLOY_E2E_BIND` set to an address and a port the bed forwards to this machine, such as `0.0.0.0:20080`, so that the browser here reaches the server in the VM. Record its line and its time. It is the first run of the suite as Playwright starts the stack itself, so it is also what proves that the stack is removed when the run lets go of it: confirm that the daemon holds no `oxploy-e2e` container afterwards. If a spec is wrong, fix the spec: it has not run against a stack yet. With push access, let the `browser` job of `.github/workflows/ci.yml` run on a pull request, and record the green run and the time of its step with the specs, which the job caps at five minutes.
- **Acceptance:** `cd admin && bunx playwright test` is green against the E2E stack, and leaves nothing on the daemon. A CI run of the `browser` job is green in under 5 minutes.
- **Verify:** `cd admin && bunx playwright test`, and the log of the `browser` job on a pull request
- **Size:** S
- **Blocked:** push: the CI run needs write access to the origin repo (REP-022)
- **Blocked:** docker: the test bed is down (`tb status` printed `docker=down` from 2026-11-24 04:45 UTC); bringing it up is the owner's decision
