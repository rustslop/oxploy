# Evidence

What was actually checked, how, and what it did not cover. First audited on 2026-11-05 at commit `faa6df6` on `master`, then rerun on the same day after the P00.S09 fixes.

## Test suites

| Check | Result |
|---|---|
| `cargo test -p oxploy-api -p oxploy-traefik`, on Linux | **1,192 passed, 0 failed, 3 ignored** |
| All other crates | Passed in the last full run, on macOS. Their code has not changed since. A full run on the test server was not possible: linking every test program at once needs more memory than it has free |
| `cargo clippy --workspace --all-targets -- -D warnings` | Clean, before the last edits, which only changed test code |
| `cargo fmt --all -- --check` | Clean |
| Admin `bun run check` | 0 errors, 18 warnings |
| Admin `bun run test` | 190 passed, in 11 files |

**Note:** tests that build an `AppState` panic at `core/crates/oxploy-api/src/state.rs:84` when no Docker socket exists. The helper is at fault, not the product, and P01.S01 fixes it.

**Why green tests did not catch the bugs below:** most tests check request parsing and logic. They run on SQLite without a real Docker and proxy. Passing them says little about whether a deploy works.

## Live smoke test

The smoke script of P00.S09 (scripts/smoke.sh) ran the real binary against real Postgres, with Swarm and Traefik inside Docker-in-Docker. Your Docker host stayed untouched, and containers were removed afterwards. It ran on a Debian 13 x86_64 server. **Result: 46 passed, 5 known bugs reported, 0 unexpected failures, and no manual workarounds.**

P01.S07 deleted the script on 2026-12-01. Its checks run in the `smoke` scenario of the E2E runner (P01.S02), which is the end-to-end check to run:

```bash
just e2e smoke
```

### Worked

| Check | Notes |
|---|---|
| Migrations on an empty Postgres | |
| `oxploy setup` on a fresh host | Starts Swarm and creates the network |
| Server boots and reports healthy | |
| Admin setup, login, session cookie | |
| Anonymous requests get 401; a member gets 403 on create | |
| Unknown API routes get 404; a mistyped field gets 422 | |
| Docker image app deploys and reaches 1/1 | |
| Application domain routes through Traefik | |
| Zero downtime | 40 of 40 requests succeeded during a redeploy |
| Stop and start | |
| Env vars reach the container, and read back | Sent the way the admin sends them |
| Dockerfile build from a custom Git URL | Repo written by the test, so nothing third-party ran |
| Raw compose with a domain | Routes through labels |
| Postgres data survives a rebuild | |
| S3 destination test | Against SeaweedFS |
| Backup to S3, listing, delete data, restore | Row came back |
| Deploy and backup notifications reach a webhook | New channels receive events by default |
| Notification test | Sends, and a dead channel gets 502 |
| Redis and LibSQL refuse clients with no credentials | Both were open before the fix |
| MySQL, MariaDB and MongoDB enforce their credentials | They already did |
| Delete removes the service | |

### Bugs still open

| Bug | Evidence | Fix |
|---|---|---:|
| **An app on a remote server deploys to the local host**, and reports success | `core/crates/oxploy-api/src/routers/application.rs:633` | P03.S02 |
| **Server validate pings the local daemon**, so it can pass a dead server. Found in code | `core/crates/oxploy-api/src/routers/server.rs` | P03.S01 |
| **CPU and memory limits are never applied.** 11 Swarm settings are also stored and ignored | `core/crates/oxploy-jobs/src/deploy.rs:2037` | P04.S01 |
| **A crash-looping container reports `done`** | `core/crates/oxploy-jobs/src/deploy.rs:2077` | P04.S03 |
| **OpenAPI document has 0 paths**, from both the API and the CLI | `core/crates/oxploy-api/src/routers/mod.rs:645` | P16.S01 |
| **A member with no project access can read an app by id** | `core/crates/oxploy-api/src/routers/application.rs` | P14.S01 |
| **Database `command` and `args` are stored and ignored**, except Redis `args`. Found in code | `core/crates/oxploy-api/src/routers/database.rs` | P07.S04 |
| **The first person to sign up on a fresh panel becomes admin.** Found in code | `core/crates/oxploy-api/src/routers/auth.rs` | P14.S11 |

### Bugs fixed in P00.S09

Each has a regression test, and `just e2e smoke` checks the ones that touch a deploy.

| Bug | Row |
|---|---|
| `oxploy setup` failed on a fresh host, because an inactive Swarm counted as active | REP-010 |
| A clean install could not deploy, because setup and deploys used different network names | REP-011 |
| No application domain routed, because Traefik rejected the generated file | REP-012 |
| Env vars never reached the container | REP-013 |
| Custom Git URLs were ignored by application deploys | REP-014 |
| Unknown API routes returned `200` HTML | REP-015 |
| Apps ignored `environment_id`, unknown fields were dropped silently, and new channels received no events | REP-016 |
| Notification and connection tests returned `200` when they failed | REP-017 |
| Swarm advertised `127.0.0.1` | REP-018 |
| Redis and LibSQL had no enforced password | REP-020 |
| A build path of `/` could build from the host's root. Found in code | REP-021 |

The smoke script kept its files outside `/tmp`, because the Docker-in-Docker image mounts its own empty `/tmp` over it. That hid the proxy's config on Linux and made every domain return 404. It was a flaw in the script, not the product; the E2E runner keeps its work directory outside `/tmp` for the same reason.

## Code review findings

Found by reading the code, and not exercised live:

| Finding | Evidence |
|---|---|
| Long work runs as `tokio::spawn` in 18 router sites, so a restart loses it | `core/crates/oxploy-api/src/routers/application.rs:638` |
| `apalis` was listed as the queue and no code used it. Removed in P02.S01, which built the `job` table instead (JOB-001, JOB-016) | `core/crates/oxploy-jobs/Cargo.toml` |
| Whitelabel settings lived in memory only — fixed in P14.S09 (persisted in `web_server_settings.whitelabeling_config`); the license store was deleted and activation still answers 501 | `core/crates/oxploy-api/src/routers/whitelabel.rs`, `core/crates/oxploy-api/src/routers/license.rs:144` |
| Stripe routes answered fake success; every one now answers 501 | `core/crates/oxploy-api/src/routers/billing.rs:22` |
| Heroku and Paketo were error stubs; both are built through `pack` since P05.S02 and not yet verified | `core/crates/oxploy-jobs/src/build.rs:965` |
| Caddy is only used during setup | `core/crates/oxploy-cli/src/setup.rs:23` |
| Rollback rows are never created by deploys. A deploy with `rollback_active` on records one since P05.S07 (APP-008), not yet verified | `core/crates/oxploy-jobs/src/rollback.rs` |
| Vault providers can be stored, but nothing reads secrets at deploy | `core/crates/oxploy-domain/src/env.rs:44` |
| `remote_servers_only` was stored and never enforced — refused since P11.S01 (SRV-024), not yet verified | `core/crates/oxploy-api/src/routers/mod.rs:114` |
| CI was disabled (the workflow file sat renamed with a `.bak` suffix) | Restored as `.github/workflows/ci.yml` in P00.S01; see REP-001 for what is and is not yet proven |
| There is no LICENSE file | `core/Cargo.toml:23` |

## Clean-room review of proprietary-derived code (P00.S05)

Dokploy keeps seven features in source-available `/proprietary` directories (SSO, SCIM, custom roles, audit logs, whitelabel, license keys, forward auth). Decision D-12 allows building them from public behaviour only. This review, done on 2026-11-06, listed every Oxploy file implementing one of those features and gave each a verdict. **Method and its limits:** the proprietary directories themselves were never opened, so nothing below is a diff against them. "Compared against upstream" means three things we may look at: the pinned upstream tree's file layout (names only), the Apache-licensed Dokploy schema files our storage mirrors, and the RFCs for OIDC and SCIM. A file was treated as *translated* when its own `Maps to:` header cited a proprietary file — including through phantom paths (`packages/server/src/routes/custom-role.ts` and `…/auditLog.ts` do not exist upstream; the real routers sit in the proprietary directory). This is an engineering safeguard, not legal advice.

| File (under `core/crates/`) | Feature | Verdict |
|---|---|---|
| `oxploy-api/src/routers/scim.rs` | SCIM | **Rewritten** from RFC 7643/7644. Pure protocol types and the filter parser moved to `oxploy-domain/src/scim.rs`, compiled and unit-tested in every build (9 tests); the header cited `dokploy/routers/proprietary/scim.ts` and is gone. The file had also never compiled: `cargo check --features cloud` failed on it (missing `ActiveModelTrait` import), so none of its old tests ever ran |
| `oxploy-api/src/routers/sso.rs` | SSO + forward auth | **Kept, citations deleted.** The sign-in flow is the RFC 6749 §4.1 authorization-code exchange with OIDC userinfo claims; storage follows the Apache-licensed upstream schema `packages/server/src/db/schema/sso.ts`; the REST surface is ours (D-17). Deleted: the proprietary `Maps to` line and two comments citing upstream internals by file/line (`auth.ts:137-145`, `sso.ts getTrustedOrigins`). The cloud-gated forward-auth section's 5 compile errors (missing `#[garde(skip)]`) are fixed. It still cannot be compiled end-to-end here — see the cloud-build finding below |
| `oxploy-api/src/routers/custom_role.rs` | Custom roles | **Kept, phantom citation deleted.** Built on our own RBAC vocabulary (`oxploy-domain/src/permissions.rs`, `"resource_type:action"` over our enums), our table (migration `m20250907_000005`) and our REST rules; nothing maps to the proprietary router |
| `oxploy-api/src/routers/audit_log.rs` | Audit logs | **Kept, phantom citation deleted.** Row shape follows the Apache-licensed upstream schema `audit-log.ts`; filters/pagination/export are our design. The entry writers are `record_auth_audit` and the cloud audit middleware |
| `oxploy-api/src/middleware/audit.rs` | Audit logs | **Kept, fixed.** Our own Axum middleware design (no upstream citation). It had two never-compiled errors, both fixed: `MemberRole::Admin` now matched, and the hand-rolled `AuditLogLayer` type replaced by `axum::middleware::from_fn_with_state` at the wiring point |
| `oxploy-api/src/routers/whitelabel.rs` | Whitelabel | **Kept.** Written as a "planned Rust equivalent" stub of our own design; no proprietary path cited. Its honesty is P00.S06's work |
| `oxploy-api/src/routers/license.rs` | License keys | **Kept.** Same as whitelabel: our stub, no proprietary citation; O-2 deletes it at 1.0 |
| `oxploy-auth/src/sso_state.rs` | SSO | **Kept.** Cites the Apache-licensed `packages/server/src/lib/auth.ts`; HMAC-signed state with expiry is standard OAuth `state` practice (RFC 6749 §10.12) |
| `oxploy-domain/src/sso.rs` | SSO | **Kept.** OIDC config shape from the Apache-licensed upstream schema; authorize-URL construction from RFC 6749/OpenID Connect |
| `oxploy-infra/src/db/entities/sso_provider.rs` | SSO | **Kept.** Mirrors the Apache-licensed upstream schema `sso.ts` (reuse with attribution per NOTICE) |
| `oxploy-infra/src/db/entities/scim_provider.rs` | SCIM | **Kept.** Mirrors the Apache-licensed upstream schema `scim.ts`; token stored as a SHA-256 hash is our hardening |
| `oxploy-infra/src/db/entities/custom_role.rs` | Custom roles | **Citation corrected.** Cited a nonexistent upstream schema `CustomRole.ts`; upstream keeps its schema inside proprietary code. The table is ours (see the router verdict), so the citation now says exactly that |
| `oxploy-infra/src/db/entities/audit_log.rs` | Audit logs | **Citation corrected.** Cited `AuditLog.ts`; the real Apache-licensed file is `audit-log.ts`, which is what the row shape follows |
| `oxploy-infra/src/db/entities/forward_auth_settings.rs` | Forward auth | **Kept.** Mirrors the Apache-licensed upstream schema `forward-auth.ts` |
| migrations `m20250511_000002` (sso_provider), `m20250511_000011` (audit_log), `m20250907_000004` (scim, forward auth) | storage | **Kept.** All cite Apache-licensed upstream schemas, which exist at the cited paths |

**SCIM behaviour changes in the rewrite** (all from RFC 7644, none visible to the admin UI): `POST /Users` now answers `201` with a `Location` header instead of `200`; `DELETE /Users/{id}` answers `204 No Content` instead of `{"ok":true}`; every user resource carries its `schemas` URN and the ListResponse carries `startIndex`/`itemsPerPage` (RFC 7643 §3.1, RFC 7644 §3.4.2); `filter=userName eq "…"` is now really applied (case-insensitive) instead of ignored, and any other filter is a `400`, never a wider match; create accepts the standard provisioning attributes (`externalId`, `displayName`, `name`, `emails`) and still rejects unknown attributes with `422`. Documented deviations: errors are RFC 9457 problem+json, not SCIM detail objects; no `/Groups`, no `PATCH`, no pagination.

**New finding — the `cloud` feature never compiled.** CI builds and tests the workspace without `--features cloud`, and nothing else turned it on. `cargo check -p oxploy-api --features cloud` failed with 27 errors on 2026-11-06: scim (2), sso forward-auth (5), audit middleware (2), settings gpu (2, from `oxploy-api/cloud` not forwarding to `oxploy-infra/cloud`), `oxploy-infra` gpu itself (1, `Vec<u8>` has no `lines()`), and the OTel tracing middleware (16, crates not in `Cargo.toml` at all). This step fixed every one except `middleware/tracing.rs` (16 errors remain): `cargo check -p oxploy-api --features cloud` now fails on tracing.rs alone, and `cargo test -p oxploy-api --features cloud` cannot link until that lands — so the rewritten SCIM handlers are compile-proven and their protocol layer is unit-tested, but no cloud-gated handler has an executed test. Tracked as REP-023 / P00.S11.

Guardrails added: `core/crates/oxploy-api/tests/cleanroom_tests.rs` fails the build if any Rust source under `core/crates` cites a proprietary path again, or if this verdict table loses a reviewed file.

## How the status of each feature was decided

| Evidence level | Meaning | Count as ✅? |
|---|---|---|
| **Live** | Ran in the smoke script of P00.S09, which P01.S07 deleted; the row says "live" | Yes |
| **Tests** | Automated tests exercise real behaviour | Yes |
| **Code** | Read the code path end to end, with no test against real infrastructure | Yes, with the row citing the code. P01 upgrades these to live |

A ✅ with code-only evidence means "looks right, not proven". Given how many claims failed the first live run, expect some of these to fall to 🟡 once P01's scenarios cover them. That is the plan working, not a surprise.

## What this audit did not cover

Be aware of these limits when reading the scoreboard:

- **Most ✅ rows were not run live.** The smoke test covers the core path only. Six database engines, all providers and all notification channels but one were not exercised.
- **No real remote server was used.** Multi-server findings come from the code, plus one test showing an app landing on the wrong host.
- **No real third-party services:** no real GitHub, Let's Encrypt, Cloudflare or cloud provider.
- **The admin UI was typechecked and unit-tested, not clicked through.** That includes the change that loads saved variables.
- **Upstream moves daily.** Dokploy and Coolify are pinned at 2026-11-04.
- **Sizes are estimates.** No plan survives contact with real code fully intact. Expect to add rows as work reveals things. The checker keeps new rows honest, but it cannot prove a plan is complete.
- **Licensing notes are not legal advice.**

## How the Rust project features were found

Features from Komodo, Pier, Temps and Ployer were added after the first audit. They came from their READMEs, docs and API definitions:

- **Komodo:** every API request type, plus its docs site.
- **Pier:** every HTTP route and subsystem folder, plus its README.
- **Temps:** every crate and API path group, plus its docs and feature maturity registry.
- **Ployer:** every HTTP route and background service, plus its README and docs.

**Limits:** none of these projects was run, as the repo rules require. So a row says what the project declares, not that it works. Temps' own docs label much of this Beta or Experimental. A Temps crate is one coarse unit, and a single row can stand for a lot of work, so the sizes for P23 to P26 are the least reliable in the plan.

## Old state of the repo

The old docs said "81/81 audit items resolved", "complete Dokploy feature parity", and "local and SSH-remote deploy working". The first live run contradicted those claims: a clean install could not deploy. The old docs are still in git history, if needed: `git log -- docs/master-plan.md`.

These still need attention outside this repo:

- `~/ps/oxploy` holds 2 stashes that exist nowhere else (P00.S07). Do not delete that folder until they are pushed.
- The old checkout shows ` D dokploy`, because Dokploy moved to `ref/dokploy` as you asked.

## CI, 2026-12-12

The fork `hmziqagent/oxploy` runs `.github/workflows/ci.yml` on every push to
`master` and on every pull request. The first fully green run is
[48997799089](https://github.com/hmziqagent/oxploy/actions/runs/48997799089)
at `3ddb029a`; the first with the performance job is
[49008880808](https://github.com/hmziqagent/oxploy/actions/runs/49008880808)
at `635e2d7e`, all nine jobs. The first fully green run was at `3ddb029a`, all eight jobs:

| Job | What it ran |
|---|---|
| `fmt + clippy` | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, the unused-dependency script and the router-spawn guard |
| `test` | `cargo test --workspace --lib --tests` on the default testcontainers Postgres 16; the doctests run in a plain local `cargo test` (their link crashed the CI runner's linker) |
| `billing feature` | fmt, clippy and `cargo test --workspace --features billing --lib --tests` |
| `end to end (just e2e)` | the eight runnable core scenarios of P01.S03 on GitHub's native Docker, each in its own DinD host |
| `browser tests (playwright)` | `bunx playwright test` against the E2E stack, 21 specs in 1.1m, the stack held and removed |
| `admin check + test + build` | 0 errors, 204 tests, the production build and its contract check |
| `deny + audit` | `cargo deny check`, `cargo audit`, `bun audit` with the written ignores |
| `performance budget` | `just bench` and `scripts/check_bench.py`: idle RSS/CPU and the 100-app listing against the committed baseline (145.6 MiB, 3.2%, 27.8 ms p95), failing on a 20% regression or over budget |
| `plan check` | `python3 scripts/check_plan.py` |

The same workflow takes `workflow_dispatch` with a `scenarios` input (a named
scenario or several) and a `proxy` input (traefik, caddy or none), so a
scenario can be proven on native Docker in parallel with the test bed. The
`proxy_none` dispatch run
[48985569134](https://github.com/hmziqagent/oxploy/actions/runs/48985569134)
passed 16/16 in 32s.
