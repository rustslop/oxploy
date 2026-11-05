# P00 — Repo reset and honest baseline

**Depends on:** nothing. This is the first plan.

**Goal:** a clean repo where CI runs, licensing is sound, and no endpoint pretends to work.

**Done means:** a clean install can deploy an app with a domain and env vars, CI is green on `master`, `scripts/check_plan.py` runs in CI, no tracked junk remains, and every stub returns `501` instead of fake success.

**Start with P00.S09.** A clean install cannot deploy anything today. `scripts/smoke.sh` proves it.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| REP-001 | CI runs fmt, clippy, tests and the plan check | O | ❌ | Workflow is disabled: `.github/workflows/ci.yml.bak` | P00.S01 |
| REP-002 | LICENSE and NOTICE files exist | O | ❌ | `core/Cargo.toml:23` declares `MIT OR Apache-2.0`, but the repo has no LICENSE or NOTICE | P00.S02 |
| REP-003 | No tracked junk | O | ❌ | `core-backup/`, `admin/playwright-report/`, `admin/test-results/`, `test-results/`, `admin/__visual_parity__/` are tracked | P00.S03 |
| REP-004 | No Dokploy names at runtime | O | ❌ | 128 hits, for example `DOKPLOY_NETWORK` in `core/crates/oxploy-jobs/src/deploy.rs:1495` and `DokployPath` | P00.S04 |
| REP-005 | Clean-room review of code that cites Dokploy `/proprietary` | O | ❌ | `core/crates/oxploy-api/src/routers/scim.rs:8` says it maps to a proprietary file; 168 files carry `Maps to:` comments | P00.S05 |
| REP-006 | No endpoint returns fake success | O | 🟡 | Fake data in `core/crates/oxploy-api/src/routers/license.rs:194` and `core/crates/oxploy-api/src/routers/whitelabel.rs:182`; TODO stubs in `core/crates/oxploy-api/src/routers/billing.rs:149` | P00.S06 |
| REP-007 | `implementation` branch and local stashes reviewed | O | ❌ | 4 commits (about 75k lines) never reached `master`; 2 stashes (one is 15.8k lines) exist only in `~/ps/oxploy` | P00.S07 |
| REP-008 | Toolchain is current | O | 🟡 | Pinned to 1.88 in `core/rust-toolchain.toml`; stable is 1.99 | P00.S08 |
| REP-009 | Fresh plan docs replace the old ones | O | ✅ | This `docs/` tree. Old docs remain in git history | — |
| REP-010 | `oxploy setup` works on a fresh host | O | ❌ | `is_swarm_active` is true for an `inactive` node: `core/crates/oxploy-infra/src/docker/client.rs:966`. Network errors are hidden at info level: `core/crates/oxploy-cli/src/setup.rs:150` | P00.S09 |
| REP-011 | A clean install can deploy | O | ❌ | Setup and `install.sh:352` create `oxploy-network`; deploys need `dokploy-network`: `core/crates/oxploy-domain/src/compose/mod.rs:276` | P00.S09 |
| REP-012 | Generated Traefik files are valid | O | ❌ | Traefik rejects `load_balancer` and `entrypoints`: `core/crates/oxploy-domain/src/traefik.rs:260`, `core/crates/oxploy-domain/src/traefik.rs:210`. No application domain routes | P00.S09 |
| REP-013 | Env vars reach containers | O | ❌ | `env_vars.to_string()` stores raw JSON: `core/crates/oxploy-api/src/routers/application.rs:903`, `core/crates/oxploy-api/src/routers/compose.rs:1498`. The parser at `core/crates/oxploy-jobs/src/deploy.rs:1743` finds nothing | P00.S09 |
| REP-014 | Custom Git URLs deploy | O | ❌ | `build_git_url` only reads `repository`: `core/crates/oxploy-jobs/src/deploy.rs:1841`. Compose reads `custom_git_url` correctly at `core/crates/oxploy-jobs/src/deploy.rs:821` | P00.S09 |
| REP-015 | Unknown API routes return 404 | O | ❌ | SPA fallback answers `200 text/html`, without auth: `core/crates/oxploy-api/src/lib.rs:103` | P00.S09 |
| REP-016 | Create and save calls honor what they accept | O | ❌ | Apps ignore `environment_id` and always use the default environment; unknown fields are silently dropped; channels ignore event flags on create | P00.S09 |
| REP-017 | Test endpoints report failure as failure | O | ❌ | `core/crates/oxploy-api/src/routers/notification.rs:536` answers "Test not implemented" with HTTP 200 | P00.S09 |
| REP-018 | Swarm init uses a routable address | O | ❌ | Hardcoded `127.0.0.1`: `core/crates/oxploy-infra/src/docker/client.rs:1021`. `install.sh:296` already detects one | P00.S09 |
| REP-020 | Redis databases have a password | O | ❌ | Only `REDIS_PASSWORD` is set: `core/crates/oxploy-api/src/routers/redis.rs:187`, with no `--requirepass`. The official image ignores it: a test with that env gave `PONG` with no auth | P00.S09 |
| REP-019 | Delete dead code | O | ❌ | `core/crates/oxploy-infra/src/databases/deploy.rs` is never called; databases run as containers from the routers | P00.S09 |

## Steps

### P00.S01 — Turn CI back on
- **Features:** REP-001
- **Depends on:** P00.S09
- **Files:** `.github/workflows/ci.yml.bak`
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
- **Do:** Rename `DOKPLOY_NETWORK` to `OXPLOY_NETWORK` with value `oxploy-network`, `DokployPath` to `SafePath`, `detach_dokploy_network` to `detach_default_network` through a new forward migration, and `getDokployVersion`-style strings. Keep upstream names only in comments that cite a file. There is no installed base before 1.0, so no compatibility shim is needed; document that in the release notes.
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

| Item on `implementation` | Lines | Used by | First guess |
|---|---:|---|---|
| `oxploy-jobs/src/cancel.rs` | 804 | P02 | Rewrite ideas; the queue design changes |
| `oxploy-jobs/src/queue.rs` | 1,073 | P02 | Drop; see [D-06](../decisions.md#locked-decisions) |
| `oxploy-jobs/src/incremental_backup.rs` | 662 | P08 | Evaluate; not an upstream feature |
| `oxploy-providers/src/token_refresh.rs` | 604 | P10 | Likely take |
| `oxploy-providers/src/webhook_utils.rs` | 693 | P10 | Compare with `master` handlers |
| `oxploy-providers/src/soft_serve.rs` | 271 | none | Drop; not in Dokploy or Coolify today |
| `oxploy-infra/src/upload.rs`, `cluster/upload.rs` | 816 | P05, P11 | Likely take |
| `oxploy-infra/src/docker/swarm_tasks.rs`, `swarm_resources.rs` | 908 | P11 | Compare |
| `oxploy-api/src/routers/swarm_resources.rs` | 792 | P11 | Compare |
| `oxploy-api/src/routers/tools.rs` | 418 | none | Drop; templates cover this |
| `oxploy-api/src/docs.rs` | 93 | P16 | Take as a starting point |
| `oxploy-api/src/middleware/ws_rate_limit.rs`, `ws_compression.rs` | 975 | P18 | Evaluate |
| `oxploy-api/tests/ws_auth_tests.rs` | 352 | P18 | Take |
| `oxploy-monitoring/src/prometheus_endpoint.rs`, `collector.rs` | 582 | P12 | Evaluate |
| `oxploy-jobs/tests/e2e_deploy.rs` | 599 | none | Drop; it says "STUB ONLY" |
| Stash 1 (117 files, 15.8k lines; May) | 15,823 | various | Likely superseded; read before dropping |
| Stash 0 (33 files, 5k lines; May) | 5,053 | various | Likely superseded; read before dropping |

### P00.S08 — Update the toolchain
- **Features:** REP-008
- **Depends on:** P00.S01
- **Do:** Bump `core/rust-toolchain.toml` and `rust-version` to current stable. Run `cargo update`. Fix new clippy findings. Add a quarterly reminder to repeat this.
- **Acceptance:** CI passes on the new toolchain with no new `allow` attributes.
- **Verify:** `cd core && cargo clippy --workspace --all-targets -- -D warnings`
- **Size:** S

### P00.S09 — Fix the showstoppers
- **Features:** REP-010, REP-011, REP-012, REP-013, REP-014, REP-015, REP-016, REP-017, REP-018, REP-019, REP-020, ENV-001, DOM-001, SRC-001, SRC-002, PRX-001, NTF-003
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
  10. Delete `core/crates/oxploy-infra/src/databases/deploy.rs` and its re-exports.
  11. Start Redis with `--requirepass`. Check that MySQL, MariaDB, Mongo and LibSQL really enforce their stored credentials too.
- **Acceptance:** `scripts/smoke.sh` reports `FIXED` for each of these and needs no workarounds. Remove the workarounds from the script as they stop being needed. Each fix has a regression test.
- **Verify:** `OXPLOY_BIN=core/target/debug/oxploy scripts/smoke.sh`
- **Size:** L
