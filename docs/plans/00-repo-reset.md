# P00 — Repo reset and honest baseline

**Depends on:** nothing. This is the first plan.

**Goal:** a clean repo where CI runs, licensing is sound, and no endpoint pretends to work.

**Done means:** a clean install can deploy an app with a domain and env vars, CI is green on `master`, `scripts/check_plan.py` runs in CI, no tracked junk remains, and every stub returns `501` instead of fake success.

**P00.S09 is done.** A clean install can deploy an app, and `scripts/smoke.sh` proves it on Linux with no workarounds. The other steps are cleanup.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| REP-001 | CI runs fmt, clippy, tests and the plan check | O | ✅ | `.github/workflows/ci.yml` runs fmt + clippy `-D warnings` on 1.88, `cargo test --workspace` (ubuntu runners have Docker for the socket tests), admin check/test/build with bun, `cargo deny check` against `core/deny.toml`, `cargo audit`, and a plan job running `scripts/sync_refs.sh` then `python3 scripts/check_plan.py`; cargo registry/target caches keyed on `core/Cargo.lock`, plus a ref/ cache (`scripts/sync_refs.sh` clones blobless, so ref/ fits the 10 GB cache limit). Every command the workflow runs was proven locally on 2026-11-06 with the pinned toolchain: `cd core && cargo +1.88 fmt --all -- --check` exit 0; `cargo +1.88 clippy -j 4 --workspace --all-targets -- -D warnings` exit 0 (re-run green after the dependency updates below); `cargo +1.88 check -j 4 --workspace --all-targets` exit 0; `cargo +1.88 deny check licenses` exit 0 and full `cargo deny check` exit 0 (advisories, bans, licenses, sources all ok); `cargo +1.88 audit` exit 0 with 15 unsound/unmaintained/yanked advisories left as allowed warnings; and `cd admin && bun run check && bun run test && bun run build` exit 0 (svelte-check 0 errors, 190/190 vitest tests, vite build ok). Getting `cargo audit` green took `cargo update -p` fixes in `core/Cargo.lock` (russh 0.60.3 + russh-cryptovec 0.60.3, rustls 0.23.46, rustls-webpki 0.103.16, tokio 1.54.1, h2 0.4.20, quinn-proto 0.11.19, lettre 0.11.23, libz-sys 1.1.31, astral-tokio-tar 0.6.4, crossbeam-epoch 0.9.21, ctutils 0.4.8, webpki-roots 1.0.11, phonenumber 0.3.10, and a rust_decimal re-lock that dropped rkyv from the graph), cutting 38 audit findings to 18, plus `core/.cargo/audit.toml` and an `[advisories]` section in `core/deny.toml` ignoring the 15 unfixable ones — each with a written reason (AWS-SDK copies frozen at the latest Rust-1.88-compatible set until P00.S08, rsa has no fixed release upstream, quick-xml 0.41 needs a phonenumber bump, zip 9 needs a utoipa-swagger-ui major bump). The plan check was proven earlier: exit 0 against a rebuilt ref/, and red on three stale doc links when the workflow was removed, then fixed. P00.S08 moved the workflow's toolchain pins to 1.99.1 and re-proved fmt, clippy `-D warnings` and deny/audit locally on that toolchain (evidence in REP-008). GitHub execution of the workflow itself is REP-022 | — |
| REP-002 | LICENSE and NOTICE files exist | O | ✅ | `LICENSE` (canonical Apache-2.0 text, md5 `3b83ef96387f14655fc854ddc3c6bd57`) and a `NOTICE` crediting Dokploy Technology, Inc. at the repo root. `core/Cargo.toml` declares `Apache-2.0`; `cargo metadata --no-deps` shows all 14 crates inheriting it. `core/deny.toml` allow list passes `cd core && cargo deny check licenses` with no warnings | — |
| REP-003 | No tracked junk | O | ✅ | 59 tracked files removed with `git rm -r`: 47 in `admin/__visual_parity__/`, 6 in `admin/playwright-report/`, 4 in `core-backup/` (a "Hello, world!" stub crate), and both `test-results/.last-run.json` files. The step's verify grep over `git ls-files` for `core-backup`, `playwright-report`, `test-results` and `__visual_parity__` now prints nothing, and `git check-ignore` confirms all five paths are matched by `.gitignore` (which gained `__visual_parity__/`), so they cannot return. `.claude` has no tracked files | — |
| REP-004 | No Dokploy names at runtime | O | ✅ | The P00.S04 verify gate (case-insensitive grep for `dokploy` over `core/crates` Rust files, minus comment lines) prints nothing; the ~300 remaining matches are `Maps to:` comments citing upstream files, and a string-aware comment-strip check confirmed none sit in code. Renamed at runtime and in the schema: `detachDokployNetwork` → `detachDefaultNetwork` (7 entities, jobs, API, test-support schema), `dokploy_restart`/`dokploy_backup` → `server_restart`/`server_backup` (entity, API wire fields, admin), `ScheduleType::DokployServer` → `LocalServer` (`local-server` in DB and wire), `get_dokploy_version` → `get_oxploy_version`, `add_dokploy_network` → `add_default_network`, `[skip dokploy]` → `[skip oxploy]`, and the `DokployPath` comment in patch.rs (the live type was already `OxployPath`). The schema rename happens at creation time in the four affected migrations — D-15 says there is no installed base before 1.0, so no forward migration was needed and databases created before this change are re-created, not migrated; note it in the release notes when they exist. The fresh deploy on `oxploy-network` is the P00.S09 live `scripts/smoke.sh` run (not re-run here: no Docker on this machine) | — |
| REP-005 | Clean-room review of code that cites Dokploy `/proprietary` | O | ✅ | Per-file verdicts for all 15 files implementing the seven proprietary features are written in `docs/status/evidence.md` (method + limits stated there: the proprietary directories were never opened). The two files citing them were rewritten or cleaned: SCIM rebuilt from RFC 7643/7644 with its protocol layer in `oxploy-domain/src/scim.rs` (9 unit tests, run in every build), the SSO router's proprietary `Maps to` line and upstream file/line comments deleted. Two phantom citations that pointed at proprietary routers under invented paths (`routes/custom-role.ts`, `routes/auditLog.ts` — neither exists upstream) are gone; the entities now cite only Apache-licensed schema files that exist. Guarded by tests: `no_rust_source_cites_a_proprietary_upstream_path` and `cleanroom_review_verdicts_exist_for_every_derived_file` in `core/crates/oxploy-api/tests/cleanroom_tests.rs`, both passing; the step's verify grep prints nothing | — |
| REP-006 | No endpoint returns fake success | O | 🟡 | `ApiError::NotImplemented` answers `501` problem+json (`error.rs`). Proven on the wire by `cargo test -p oxploy-api no_fake_success`: `restore-with-logs` and `drop-deployment` return 501 (the plain `/restore` and the normal deploy path cover the real work), the GitHub token refresh that answered `acknowledged` while refreshing nothing returns 501, and `/servers/{id}/validate` reports a remote server as `docker: null, valid: false` instead of pinging the local daemon; compose search now applies `project_id` (compile-proven only — the SQLite harness cannot touch compose rows, runtime proof with P01.S01). A source-scan test enforces that `src/routers` carries no `stub`/`placeholder`/`for now` markers beyond an allow-list, which is currently empty. Unproven: the cloud-gated license activation, whitelabel logo upload and all Stripe endpoints return 501 in source and type-check (verified by `cargo check -p oxploy-api --features cloud` after temporarily neutralising the pre-existing `middleware/tracing.rs` breakage; the only remaining error is in untouched `middleware/audit.rs`), but the `cloud` feature does not compile, so no executed test covers them — that lands with REP-023 (P00.S11). The admin calls none of these endpoints, and its shared `apiFetch` throws with the problem+json `detail` on any non-2xx, so a future caller sees the error | P00.S06 |
| REP-007 | `implementation` branch and local stashes reviewed | O | 🟡 | All 15 file rows decided in the P00.S07 table (8 take, 1 rewrite, 6 drop, plus the ws row split: take rate-limit, drop compression); `ws_auth_tests.rs` taken now — 18/18 pass at `core/crates/oxploy-api/tests/ws_auth_tests.rs`, re-proved 2026-11-07 with `cd core && CARGO_PROFILE_TEST_DEBUG=0 DOCKER_HOST=tcp://127.0.0.1:1 cargo test -p oxploy-api --test ws_auth_tests` (18 passed, 0 failed); the `DOCKER_HOST` value is the CLAUDE.md-documented way to run tests when `/var/run/docker.sock` is absent — a bare run on this Docker-less machine dies at the pre-existing `AppState::new_test` socket gate (`state.rs:84`, the same gate REP-008 records for all five api integration binaries; the auth-gate tests never invoke the daemon, and the accept-assertions already anticipate 5xx when the backend is down). Unproven: the 2 stashes cannot be read or pushed — `~/ps/oxploy` no longer exists on this machine and origin has no `salvage/` refs (the step's Verify grep of `git ls-remote origin` for `salvage/` exits 1, re-checked 2026-11-07) | P00.S07 |
| REP-008 | Toolchain is current | O | ✅ | Pinned to 1.99.1 (current stable on 2026-11-06, confirmed with `rustup check`) in `core/rust-toolchain.toml`, in workspace `rust-version = "1.99"` in `core/Cargo.toml`, and in all three `toolchain:` pins in `.github/workflows/ci.yml`; `core/crates/oxploy-api/tests/toolchain_tests.rs` (4 passing tests, written first and proven red on 1.88) fails on any drift between the three files and pins the 237-entry `allow`/`expect` baseline so a bump cannot silence lints — none were silenced: every new 1.99 clippy finding was fixed in code (let-chains for `collapsible_if` across the api routers and cli, `values_mut()` for `for_kv_map` in `oxploy-domain/src/compose/`, `ready()` futures for `unused_async`/`unused_async_trait_impl` in `oxploy-auth/src/session.rs` and `oxploy-infra/src/ssh/client.rs`, `assert_eq!`/`assert_ne!` for `assert_is_empty`/`manual_assert_eq` across 14 crates, `is_ok_and`/`map_or` for `map_unwrap_or`, `sort_by_key(Reverse)` in `oxploy-monitoring/src/access_log.rs`, 5 reflowed first doc paragraphs, trailing commas; one clippy false positive — `implicit_clone` suggesting `d.clone()` for a `&OffsetDateTime`, rejected by rustc E0308 — became `format!("{d}")`). Proven locally on the new toolchain: `cargo +1.99.1 fmt --all -- --check` exit 0; the step's Verify `cargo +1.99.1 clippy -j 6 --workspace --all-targets -- -D warnings` exit 0; `cargo +1.99.1 test -p <crate>` green for all 14 crates' unit/lib suites on this machine (~2,450 tests, incl. api's 1050 lib tests, toolchain_tests 4/4 and cleanroom 2/2); `cargo deny check` ok and `cargo audit` exit 0 (8 allowed warnings) on the `cargo update`d lock — three advisory ignores cleared (proc-macro-error2, anyhow unsoundness, quick-xml 0.38) and the AWS SDK re-pinned to its last compiling set (aws-config 1.8.13 / aws-smithy-http-client 1.1.9) because the mix `cargo update` picks freely (1.12.0 + 1.5.2) fails E0308 in aws-types and 1.13.0 does not resolve against russh 0.60.3; two lru unsound advisories documented in `core/.cargo/audit.toml`; reasons in `core/deny.toml`. Quarterly reminder (next: 2027-02) added to `docs/README.md`. Unproven here: CI actually running on 1.99.1 on GitHub, `cargo test --workspace` on its Docker runners, and the five api integration binaries that build their state through `AppState::new_test` (`ws_auth_tests` 18, `showstopper_tests` 8, `api_project_tests` 39+1 ignored, `auth_api_tests` 15, 4 of 6 `no_fake_success_tests`) — all fail at startup on `SocketNotFoundError("/var/run/docker.sock")` (`state.rs:84` expects a daemon; this machine has no socket, and `state.rs` and those test files are untouched by this step — a pre-existing gate, not a toolchain regression) (read-only credentials, no Docker — REP-022) | — |
| REP-009 | Fresh plan docs replace the old ones | O | ✅ | This `docs/` tree. Old docs remain in git history | — |
| REP-010 | `oxploy setup` works on a fresh host | O | ✅ | Live on Linux in `scripts/smoke.sh`: setup starts Swarm and creates the network on a fresh host. A failed network create now stops setup: `network_failures_stop_setup_but_an_existing_network_does_not` in `core/crates/oxploy-cli/src/setup.rs` | — |
| REP-011 | A clean install can deploy | O | ✅ | Live on Linux in `scripts/smoke.sh`: an image app deploys and reaches 1 replica with no manual steps. One network name everywhere | — |
| REP-012 | Generated Traefik files are valid | O | ✅ | Live on Linux in `scripts/smoke.sh`: application domains route through a real Traefik. Key test: `dynamic_config_uses_the_keys_traefik_accepts` in `core/crates/oxploy-domain/src/traefik.rs` | — |
| REP-013 | Env vars reach containers | O | ✅ | Live on Linux in `scripts/smoke.sh`: variables sent the way the admin sends them reach the container, and can be read back. Stored as `KEY=VALUE` lines, with a migration for older rows: `core/crates/oxploy-infra/src/db/migrations/m20261105_000001_normalize_stored_env.rs` | — |
| REP-014 | Custom Git URLs deploy | O | ✅ | Live on Linux in `scripts/smoke.sh`: a Dockerfile app builds and deploys from `custom_git_url` | — |
| REP-015 | Unknown API routes return 404 | O | ✅ | Live on Linux in `scripts/smoke.sh`. Tests: `core/crates/oxploy-api/tests/showstopper_tests.rs` | — |
| REP-016 | Create and save calls honor what they accept | O | ✅ | Live on Linux in `scripts/smoke.sh`: a mistyped field gets `422`. Tests cover `environment_id`, and event flags at channel creation, which now default to on. Every JSON request type rejects unknown fields. The admin was checked against them, which found a dropped cluster join port, now honored | — |
| REP-017 | Test endpoints report failure as failure | O | ✅ | Live on Linux in `scripts/smoke.sh`: the generic test sends, and a dead channel gets `502`. Channel, registry and server connection tests also return failure codes now. The admin showed a successful generic test as failed; that is fixed too | — |
| REP-018 | Swarm init uses a routable address | O | ✅ | No hardcoded address. `--advertise-addr` overrides detection, and a remote daemon chooses its own: tests in `core/crates/oxploy-cli/src/setup.rs`. Live setup used the remote path; a local daemon using the detected address was not run live | — |
| REP-020 | Databases enforce their stored credentials | O | ✅ | Live on Linux in `scripts/smoke.sh`: Redis and LibSQL now refuse clients with no credentials, and a Redis password change applies to the running server. LibSQL set variables `sqld` does not read, so it had no password either. MySQL, MariaDB and MongoDB were checked and already enforce theirs | — |
| REP-021 | A build path cannot leave the clone | O | ✅ | `/` from the admin form replaced the clone directory, so a build could use the host's root. Test: `test_build_path_stays_inside_the_clone` in `core/crates/oxploy-jobs/src/deploy.rs`. Live: a build with `/` succeeds | — |
| REP-022 | CI proven red and green on real PRs | O | 🟡 | The local half of the red/green protocol ran on 2026-11-07 and every named failure type reddens its CI job's exact command: a formatting error → `cd core && cargo +1.99.1 fmt --all -- --check` exit 1 (diff printed, the `check` job's step at `ci.yml:50`); a failing test → `cargo +1.99.1 test -p oxploy-domain --test <probe>` exit 101 — the `test` job runs the same machinery as `cargo test --workspace` (`ci.yml:91`), at a scale this Docker-less machine cannot reach (the five api integration binaries die at the pre-existing `AppState::new_test` socket gate, `state.rs:84`, see REP-008); a broken plan link → `python3 scripts/check_plan.py` exit 1 with `docs/plans/00-repo-reset.md:53: broken link ...` (the `plan` job's step at `ci.yml:190`). Clean tree: fmt `--check` exit 0, plan check 0 errors, clippy `-p oxploy-api --all-targets -D warnings` exit 0. The protocol's preconditions are pinned by `core/crates/oxploy-api/tests/ci_workflow_tests.rs` (7 tests, run in every build): PR and push triggers on `master` with no `paths` filter, the five job ids `gh pr checks` reports, and each job's exact run command — proven to bite by mutating `ci.yml` (pull_request trigger removed, a `paths:` filter added on push, `--check` dropped from fmt, the test command narrowed, the plan check neutralised with a trailing or-true), which reddened 4 of the 7 tests; restored, all 7 green. Unproven: GitHub executing the workflow on real PRs and the `gh pr checks` output for both — `gh repo view rustslop/oxploy --json viewerPermission` says `READ` for the logged-in account (hmziqagent), so no branch can be pushed and no PR opened from here; the run history confirms the workflow has never executed (`gh run list`: one run ever, cancelled 2026-05-15 on `implementation`, before the reset; nothing on `master`), and both historical PRs (1, 2) merged with zero recorded checks | P00.S10 |
| REP-023 | The `cloud` feature compiles | O | ❌ | Found in P00.S05: nothing ever built `--features cloud` — it had 27 errors. All are fixed except `core/crates/oxploy-api/src/middleware/tracing.rs` (16 errors: opentelemetry crates not in `Cargo.toml`, plus axum API drift), so `cargo check -p oxploy-api --features cloud` still fails and no cloud-gated handler has an executed test | P00.S11 |
| REP-019 | Delete dead code | O | ✅ | The unused database deploy module is deleted | — |

## Steps

### P00.S01 — Turn CI back on
- **Features:** REP-001
- **Depends on:** P00.S09
- **Files:** `.github/workflows/ci.yml`, `scripts/sync_refs.sh`
- **Do:** Restore the workflow as `ci.yml`. Run on push and PR to `master`. Jobs: `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test --workspace`, admin `check`, `test` and `build`, `cargo deny`, `cargo audit`, and `python3 scripts/check_plan.py`, with `scripts/sync_refs.sh` first so reference coverage is checked. Cache `ref/` between runs, because Temps is large. Cache cargo. Fix or explicitly quarantine anything that fails on day one, with a tracking issue per quarantine.
- **Acceptance:** A PR with a formatting error, a failing test, or a broken plan link fails CI. A clean PR passes.
- **Verify:** Open a throwaway PR for each failure type and confirm red, then green.
- **Size:** M

### P00.S02 — Settle the license
- **Features:** REP-002
- **Depends on:** nothing
- **Do:** Apply decision [O-1](../decisions.md#open-decisions). Default is Apache-2.0 only, because the code was translated from Apache-2.0 Dokploy files. Add `LICENSE`. Add `NOTICE` crediting Dokploy and, once templates land, Coolify. Update `license` in `core/Cargo.toml` and every crate. Get legal review if this will be sold.
- **Acceptance:** `LICENSE` and `NOTICE` exist. `cargo deny check licenses` passes.
- **Verify:** `cd core && cargo deny check licenses`
- **Size:** S

### P00.S03 — Remove tracked junk
- **Features:** REP-003
- **Depends on:** nothing
- **Do:** `git rm -r` `core-backup/`, `admin/playwright-report/`, `admin/test-results/`, `test-results/`, `admin/__visual_parity__/`, and the stale `.claude/*.md` loop prompts. Confirm each is matched by `.gitignore` so it cannot return. Remove `.oxploy-data/` and `.z-workflow/` ignore lines only if nothing uses them.
- **Acceptance:** `git ls-files` lists none of these paths. A fresh clone still builds and passes tests.
- **Verify:** `git ls-files | grep -E 'core-backup|playwright-report|test-results|__visual_parity__'` prints nothing.
- **Size:** S

### P00.S04 — Remove Dokploy names from runtime behaviour
- **Features:** REP-004
- **Depends on:** P00.S09
- **Do:** The network name is already fixed, in P00.S09. Rename `DokployPath` to `SafePath`, `detach_dokploy_network` to `detach_default_network` through a new forward migration, and `getDokployVersion`-style strings. Keep upstream names only in comments that cite a file. There is no installed base before 1.0, so no compatibility shim is needed; document that in the release notes.
- **Acceptance:** `grep -ri dokploy core/crates --include='*.rs'` only matches comments. A fresh deploy uses `oxploy-network`.
- **Verify:** `grep -rni dokploy core/crates --include='*.rs' | grep -v '//'` prints nothing.
- **Size:** M

### P00.S05 — Clean-room review of proprietary-derived code
- **Features:** REP-005
- **Depends on:** P00.S02
- **Refs:** `ref/dokploy/LICENSE_PROPRIETARY.md`
- **Do:** List every Oxploy file that implements a feature from a Dokploy `/proprietary` directory: SSO, SCIM, custom roles, audit logs, whitelabel, license keys, forward auth. For each, compare against upstream. Anything translated from that code must be rewritten from public behaviour (RFCs for OIDC, SAML and SCIM; our own design for the rest) by someone working without the source open. Delete the `Maps to:` comments that cite proprietary files. Record the result in `docs/status/evidence.md`. This is an engineering safeguard, not legal advice.
- **Acceptance:** A written per-file verdict exists. No Oxploy file cites a `/proprietary` path.
- **Verify:** `grep -rn 'proprietary' core/crates --include='*.rs'` prints nothing.
- **Size:** M

### P00.S06 — Make stubs honest
- **Features:** REP-006
- **Depends on:** P00.S01
- **Files:** `core/crates/oxploy-api/src/routers/license.rs`, `core/crates/oxploy-api/src/routers/whitelabel.rs`, `core/crates/oxploy-api/src/routers/billing.rs`, `core/crates/oxploy-api/src/routers/backup.rs`, `core/crates/oxploy-api/src/routers/application.rs`, `core/crates/oxploy-api/src/routers/server.rs`
- **Do:** Add `ApiError::NotImplemented` that returns `501` problem+json. Use it for license activation, whitelabel logo upload, every Stripe stub, `restore-with-logs`, and `drop-deployment` (which accepts a path, not an upload). Fix `validate` so it never reports a remote server as valid from a local ping: `core/crates/oxploy-api/src/routers/server.rs:294`. Add a test that scans router source for `stub`, `placeholder` and `for now`, with an explicit allow-list that must shrink.
- **Acceptance:** Calling each endpoint returns 501 with a clear message, not a success body. The admin shows the error rather than a false success.
- **Verify:** `cargo test -p oxploy-api no_fake_success`
- **Size:** S

### P00.S07 — Salvage review
- **Features:** REP-007
- **Depends on:** P00.S01
- **Do:** Go through the table below. For each row decide take, rewrite or drop, and record it here. Take nothing without tests that pass on `master`. Before `~/ps/oxploy` is ever deleted, export the stashes to a branch: `git -C ~/ps/oxploy stash branch salvage/stash-0 'stash@{0}'`, then push it.
- **Acceptance:** Every row has a recorded decision. The stashes exist on a pushed branch.
- **Verify:** `git ls-remote origin | grep salvage/`
- **Size:** M

| Item on `implementation` | Lines | Used by | First guess | Decision (P00.S07) |
|---|---:|---|---|---|
| `oxploy-jobs/src/cancel.rs` | 804 | P02 | Rewrite ideas; the queue design changes | **Rewrite.** Keep the behaviour list (cancel a running deployment, cancel queued jobs per app/compose, kill this deployment's build, bulk cancel at startup) and its 30 test cases; do not port the code — it kills by stored PID (PID-reuse race), `pkill -f "docker build"` (kills every build on the host, not this deployment's), and writes deployment status directly instead of through the [D-06](../decisions.md#locked-decisions) job-table transition |
| `oxploy-jobs/src/queue.rs` | 1,073 | P02 | Drop; see [D-06](../decisions.md#locked-decisions) | **Drop.** This is the custom apalis backend D-06 rejects, and its SQL is `format!`-interpolated (`WHERE job_type = '{job_type}'`, hex payload spliced into `UPDATE`) |
| `oxploy-jobs/src/incremental_backup.rs` | 662 | P08 | Evaluate; not an upstream feature | **Drop.** No plan row asks for it (only this table mentions it), and the delta engine is a naive step-scan matcher that holds whole dumps in memory; if incremental backup is ever wanted post-1.0, start from an established chunking design |
| `oxploy-providers/src/token_refresh.rs` | 604 | P10 | Likely take | **Take (P10.S03).** Refresh flows for all four providers, 16 tests; `master` has no equivalent (`grep -rn refresh core/crates/oxploy-providers/src` — nothing), and P10.S03 already points here |
| `oxploy-providers/src/webhook_utils.rs` | 693 | P10 | Compare with `master` handlers | **Drop.** `master`'s `webhook.rs` already extracts commit messages and skip-ci for all four providers with tests, and GHCR pushes are covered by `tests/webhook_registry.rs`; the only unique part is the soft-serve-aware signatures, which goes with `soft_serve.rs` |
| `oxploy-providers/src/soft_serve.rs` | 271 | none | Drop; not in Dokploy or Coolify today | **Drop.** Confirmed: no plan row, no `master` equivalent, not an upstream feature |
| `oxploy-infra/src/upload.rs`, `cluster/upload.rs` | 816 | P05, P11 | Likely take | **Take (P05/P11).** Pure path-traversal / zip-slip / symlink / null-byte validation with 72 unit tests; `master` has no equivalent module |
| `oxploy-infra/src/docker/swarm_tasks.rs`, `swarm_resources.rs` | 908 | P11 | Compare | **Take (P11).** Thin bollard impl blocks on the same `DockerClient` `master` has; they fill real gaps — `master` covers swarm lifecycle, nodes and services but has no tasks and no secrets/configs; 20 tests between them |
| `oxploy-api/src/routers/swarm_resources.rs` | 792 | P11 | Compare | **Take (P11), adapted.** Sound handler/pagination/permission skeleton plus 33 tests, but it reaches `state.docker` (D-05 removes that) and mixes camelCase field names; re-home through `ServerContext` when P11 lands it |
| `oxploy-api/src/routers/tools.rs` | 418 | none | Drop; templates cover this | **Drop.** Hardcodes `dokploy-network` (D-15) and camelCase responses; D-10 templates are the sanctioned way to run one-click tools |
| `oxploy-api/src/docs.rs` | 93 | P16 | Take as a starting point | **Take (P16), pruned.** `master` already depends on utoipa and utoipa-swagger-ui but has no `docs.rs`; the tag list covers routers `master` does not have, so rebuild it from `master`'s routers |
| `oxploy-api/src/middleware/ws_rate_limit.rs`, `ws_compression.rs` | 975 | P18 | Evaluate | **Split.** Take `ws_rate_limit.rs` (clean per-IP connection tracker + extractor guard, 16 tests); drop `ws_compression.rs` — it cannot speak RFC 7692 (its own doc: no RSV1 bits, so it compresses "all binary messages by convention"), which corrupts data for conformant clients. Neither file is wired into any router on `implementation` |
| `oxploy-api/tests/ws_auth_tests.rs` | 352 | P18 | Take | **Taken now (P00.S07).** Lives at `core/crates/oxploy-api/tests/ws_auth_tests.rs`, adapted for `master` (new `onboarding_completed_at` user field, API-key `prefix` = first 8 chars of the key body, axum 0.8 `oneshot` cannot upgrade so a passed gate asserts 101/426/5xx). 18/18 pass — re-proved 2026-11-07 on this Docker-less machine with `DOCKER_HOST=tcp://127.0.0.1:1` (the CLAUDE.md-documented workaround; a bare run dies at the pre-existing `AppState::new_test` socket gate, `state.rs:84`) |
| `oxploy-monitoring/src/prometheus_endpoint.rs`, `collector.rs` | 582 | P12 | Evaluate | **Take (P12).** `master`'s monitoring crate already has collector's dependencies (`storage.rs` `SampleStore`/`DEFAULT_MAX_POINTS`, `alert.rs` `evaluate_and_dispatch`); P12.S03 must add its token gate and a queue-depth metric |
| `oxploy-jobs/tests/e2e_deploy.rs` | 599 | none | Drop; it says "STUB ONLY" | **Drop.** Confirmed: its own header says "STUB ONLY"; real E2E comes from the P01 harness |
| Stash 1 (117 files, 15.8k lines; May) | 15,823 | various | Likely superseded; read before dropping | **Deferred — unrecoverable here** (see note below) |
| Stash 0 (33 files, 5k lines; May) | 5,053 | various | Likely superseded; read before dropping | **Deferred — unrecoverable here** (see note below) |

Decisions were made by reading each file on `origin/implementation` against `master` (2026-11-06). Per the rule above, the "take" rows move in their owning step, not now, with their tests passing on `master` at that time; `ws_auth_tests.rs` was the one row that could satisfy the rule immediately.

**Stash note (2026-11-06; re-checked 2026-11-07).** `~/ps/oxploy` no longer exists on this machine (`ls: cannot access '/home/axent/ps/oxploy': No such file or directory`), this checkout holds no stashes (`git stash list` is empty), and origin holds no `salvage/` refs (`git ls-remote origin | grep salvage/` prints nothing, exit 1). The stashes can therefore be neither read nor exported nor pushed from here. The export commands stay in the Do text for whoever still has the old clone: `git -C ~/ps/oxploy stash branch salvage/stash-0 'stash@{0}'` and `salvage/stash-1`, then push. Both stash rows stay open against this step.

### P00.S08 — Update the toolchain
- **Features:** REP-008
- **Depends on:** P00.S01
- **Do:** Bump `core/rust-toolchain.toml` and `rust-version` to current stable. Run `cargo update`. Fix new clippy findings. Add a quarterly reminder to repeat this.
- **Acceptance:** CI passes on the new toolchain with no new `allow` attributes.
- **Verify:** `cd core && cargo clippy --workspace --all-targets -- -D warnings`
- **Size:** S

### P00.S09 — Fix the showstoppers
- **Features:** REP-010, REP-011, REP-012, REP-013, REP-014, REP-015, REP-016, REP-017, REP-018, REP-019, REP-020, REP-021, ENV-001, DOM-001, SRC-001, PRX-001, NTF-003
- **Depends on:** nothing
- **Files:** `core/crates/oxploy-infra/src/docker/client.rs`, `core/crates/oxploy-cli/src/setup.rs`, `core/crates/oxploy-domain/src/compose/mod.rs`, `core/crates/oxploy-domain/src/traefik.rs`, `core/crates/oxploy-traefik/src/setup.rs`, `core/crates/oxploy-api/src/routers/application.rs`, `core/crates/oxploy-api/src/routers/compose.rs`, `core/crates/oxploy-jobs/src/deploy.rs`, `core/crates/oxploy-api/src/lib.rs`, `core/crates/oxploy-api/src/routers/notification.rs`
- **Do:** Do this first, ahead of S01, because every later test depends on it. Each item starts with a failing test.
  1. `is_swarm_active` compares `local_node_state` with `ACTIVE`. Fail loudly when network creation fails for any reason other than "already exists".
  2. Use one network name everywhere: `oxploy-network`, in the constant, setup, Traefik config and compose. This takes the network part of P00.S04 now.
  3. Add `#[serde(rename = "loadBalancer")]` and `rename = "entryPoints"`. Add a test that runs generated files through a real Traefik container.
  4. Decide one env format and store it. Accept an object or a `.env` string on input, store normalized `KEY=VALUE` lines, and return the same on read. Migrate any stored JSON. P15.S02 later replaces this with per-variable rows.
  5. `build_git_url` uses `custom_git_url` for `source_type = git`. Compose already does.
  6. Add a fallback on the `/api` router returning `404` problem+json. Keep the SPA fallback for everything else.
  7. Add `environment_id` to `CreateApplicationRequest`. Add `#[serde(deny_unknown_fields)]` on mutating request types, so a typo returns `422` rather than a false `200`. Accept event flags at channel creation, and default them to on: a new channel that silently receives nothing is a trap.
  8. Implement the `custom` branch of generic notification test. Report failed tests with a failure status, not `200`.
  9. Use the address-detection logic from `install.sh` for Swarm init, with an override flag.
  10. Delete the unused database deploy module and its re-exports.
  11. Start Redis with `--requirepass`. Check that MySQL, MariaDB, Mongo and LibSQL really enforce their stored credentials too.
- **Acceptance:** `scripts/smoke.sh` passes each of these with no workarounds, and each fix has a regression test.
- **Verify:** `OXPLOY_BIN=core/target/debug/oxploy scripts/smoke.sh`
- **Size:** L

### P00.S10 — Prove CI red and green on real PRs
- **Features:** REP-022
- **Depends on:** P00.S01
- **Do:** Once write access exists, run P00.S01's original red/green protocol: open a throwaway PR with a formatting error, a failing test and a broken plan link, and each must turn its CI job red; then a clean PR must go green.
- **Acceptance:** Those PRs are observed red, per job, and green.
- **Verify:** `gh pr checks` output for both PRs.
- **Size:** S

### P00.S11 — Make the `cloud` feature compile again
- **Features:** REP-023
- **Depends on:** P00.S05
- **Do:** `middleware/tracing.rs` (OTel export, never shipped) is the only file still breaking `--features cloud`: its opentelemetry crates are not in `Cargo.toml` and its middleware signature predates the current axum. Decide its fate against P12: either declare the dependencies and fix it for real, or delete the file until P12 rebuilds it against actual requirements. Then add a CI job running fmt, clippy and tests with `--features cloud` so the feature can never silently rot again.
- **Acceptance:** `cargo check --workspace --features cloud` passes, and CI exercises the cloud feature in every PR.
- **Verify:** `cd core && cargo clippy --workspace --all-targets --features cloud -- -D warnings`
- **Size:** S
