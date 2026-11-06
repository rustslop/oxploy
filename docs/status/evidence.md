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

`scripts/smoke.sh` runs the real binary against real Postgres, with Swarm and Traefik inside Docker-in-Docker. Your Docker host stays untouched, and containers are removed afterwards. It ran on a Debian 13 x86_64 server. **Result: 46 passed, 5 known bugs reported, 0 unexpected failures, and no manual workarounds.**

Run it yourself:

```bash
cd core && cargo build -p oxploy-cli && cd .. && OXPLOY_BIN=core/target/debug/oxploy scripts/smoke.sh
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
| **Database `command` and `args` are stored and ignored**, except Redis `args`. Found in code | `core/crates/oxploy-api/src/routers/postgres.rs` | P07.S04 |
| **The first person to sign up on a fresh panel becomes admin.** Found in code | `core/crates/oxploy-api/src/routers/auth.rs` | P14.S11 |

### Bugs fixed in P00.S09

Each has a regression test, and the smoke test checks the ones that touch a deploy.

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

The smoke script keeps its files outside `/tmp`, because the Docker-in-Docker image mounts its own empty `/tmp` over it. That hid the proxy's config on Linux and made every domain return 404. It was a flaw in the script, not the product.

## Code review findings

Found by reading the code, and not exercised live:

| Finding | Evidence |
|---|---|
| Long work runs as `tokio::spawn` in 18 router sites, so a restart loses it | `core/crates/oxploy-api/src/routers/application.rs:638` |
| `apalis` is listed as the queue, and no code uses it | `core/crates/oxploy-jobs/Cargo.toml:17` |
| Whitelabel and license use in-memory stubs | `core/crates/oxploy-api/src/routers/whitelabel.rs:89`, `core/crates/oxploy-api/src/routers/license.rs:195` |
| Stripe routes are stubs | `core/crates/oxploy-api/src/routers/billing.rs:150` |
| Railpack, Heroku and Paketo are error stubs | `core/crates/oxploy-jobs/src/build.rs:553` |
| Caddy is only used during setup | `core/crates/oxploy-cli/src/setup.rs:23` |
| Rollback rows are never created by deploys | `core/crates/oxploy-api/src/routers/rollbacks.rs:70` |
| Vault providers can be stored, but nothing reads secrets at deploy | `core/crates/oxploy-domain/src/env.rs:44` |
| `remote_servers_only` is stored and never enforced | `core/crates/oxploy-infra/src/db/services/infra.rs:1093` |
| CI was disabled (the workflow file sat renamed with a `.bak` suffix) | Restored as `.github/workflows/ci.yml` in P00.S01; see REP-001 for what is and is not yet proven |
| There is no LICENSE file | `core/Cargo.toml:23` |

## How the status of each feature was decided

| Evidence level | Meaning | Count as ✅? |
|---|---|---|
| **Live** | Ran in `scripts/smoke.sh`; the row says "live" | Yes |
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
