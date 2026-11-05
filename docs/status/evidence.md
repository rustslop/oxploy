# Evidence

What was actually checked, how, and what it did not cover. Audited on 2026-11-05 at commit `faa6df6` on `master`.

## Test suites

| Check | Result |
|---|---|
| `cargo test --workspace` | **2,487 passed, 0 failed, 10 ignored** |
| `cargo clippy --workspace --all-targets -- -D warnings` | Clean |
| `cargo fmt --all -- --check` | Clean |
| Admin `bun run check` | 0 errors, 18 warnings |
| Admin `bun run test` | 188 passed, in 11 files |
| Admin `bun run build` | Passes |

**Note:** the first test run showed 54 failures. All 54 panicked at `core/crates/oxploy-api/src/state.rs:84`, because this machine has no `/var/run/docker.sock`. With `DOCKER_HOST` set they pass. The helper is at fault, not the product, and P01.S01 fixes it.

**Why green tests did not catch the bugs below:** most tests check request parsing and logic. They run on SQLite without a real Docker and proxy. Passing them says little about whether a deploy works.

## Live smoke test

`scripts/smoke.sh` runs the real binary against real Postgres, with Swarm and Traefik inside Docker-in-Docker. Your Docker host stays untouched, and everything is removed afterwards. **Result: 24 passed, 12 known bugs reported, 0 unexpected failures.**

Run it yourself:

```bash
cd core && cargo build -p oxploy-cli && cd .. && OXPLOY_BIN=core/target/debug/oxploy scripts/smoke.sh
```

### Worked

| Check | Notes |
|---|---|
| Migrations on an empty Postgres | |
| Server boots and reports healthy | |
| Admin setup, login, session cookie | |
| Anonymous requests get 401; a member gets 403 on create | |
| Docker image app deploys and reaches 1/1 | After a manual network workaround |
| Zero downtime | 40 of 40 requests succeeded during a redeploy |
| Stop and start | |
| Dockerfile build from Git | Repo written by the test, so nothing third-party ran. URL set via `repo_url` |
| Raw compose with a domain | Routes through labels, with no YAML workaround needed |
| Postgres data survives a rebuild | |
| S3 destination test | Against SeaweedFS |
| Backup to S3, listing, delete data, restore | Row came back |
| Deploy and backup notifications reach a webhook | After enabling flags by hand |
| Delete removes the service | |

### Bugs found

| # | Bug | Evidence | Fix |
|---|---|---|---:|
| 1 | **`oxploy setup` fails on a fresh host.** `is_swarm_active` is true for an inactive node, so Swarm is never initialized | `core/crates/oxploy-infra/src/docker/client.rs:966` | P00.S09 |
| 2 | **A clean install cannot deploy.** Setup creates `oxploy-network`; deploys need `dokploy-network` | `core/crates/oxploy-domain/src/compose/mod.rs:276`, `install.sh:352` | P00.S09 |
| 3 | **No application domain routes.** Traefik rejects `load_balancer` and `entrypoints` in the generated file | `core/crates/oxploy-domain/src/traefik.rs:260` | P00.S09 |
| 4 | **Env vars never reach the container.** The admin's JSON is stored raw, and the parser finds nothing. A string gets literal quotes | `core/crates/oxploy-api/src/routers/application.rs:903` | P00.S09 |
| 5 | **Custom Git URLs are ignored** by application deploys | `core/crates/oxploy-jobs/src/deploy.rs:1841` | P00.S09 |
| 6 | **An app on a remote server deploys to the local host**, and reports success | `core/crates/oxploy-api/src/routers/application.rs:616` | P03.S02 |
| 7 | **Server validate pings the local daemon**, so it can pass a dead server. Found in code | `core/crates/oxploy-api/src/routers/server.rs:294` | P03.S01 |
| 8 | **CPU and memory limits are never applied.** 11 Swarm settings are also stored and ignored | `core/crates/oxploy-jobs/src/deploy.rs:2015` | P04.S01 |
| 9 | **A crash-looping container reports `done`** | `core/crates/oxploy-jobs/src/deploy.rs:2055` | P04.S03 |
| 10 | **Unknown API routes return `200` HTML**, without auth | `core/crates/oxploy-api/src/lib.rs:103` | P00.S09 |
| 11 | **OpenAPI document has 0 paths**, from both the API and the CLI | `core/crates/oxploy-api/src/routers/mod.rs:643` | P16.S01 |
| 12 | **A member with no project access can read an app by id** | `core/crates/oxploy-api/src/routers/application.rs` | P14.S01 |
| 13 | **Generic notification test says "not implemented"** with HTTP 200 | `core/crates/oxploy-api/src/routers/notification.rs:536` | P00.S09 |
| 14 | Apps ignore `environment_id`. Unknown fields are dropped silently. New channels ignore event flags | Seen live | P00.S09 |
| 15 | **Redis databases have no password.** Only an env var is set, and the official image ignores it. Tested directly: `redis-cli ping` returned `PONG` with no auth | `core/crates/oxploy-api/src/routers/redis.rs:187` | P00.S09 |

Bugs 1 to 5 and 15 are why P00.S09 comes first. Each one is small, and together they stop a new user from getting anything running.

## Code review findings

Found by reading the code, and not exercised live:

| Finding | Evidence |
|---|---|
| Long work runs as `tokio::spawn` in 18 router sites, so a restart loses it | `core/crates/oxploy-api/src/routers/application.rs:621` |
| `apalis` is listed as the queue, and no code uses it | `core/crates/oxploy-jobs/Cargo.toml:17` |
| Whitelabel and license use in-memory stubs | `core/crates/oxploy-api/src/routers/whitelabel.rs:88`, `core/crates/oxploy-api/src/routers/license.rs:194` |
| Stripe routes are stubs | `core/crates/oxploy-api/src/routers/billing.rs:149` |
| Railpack, Heroku and Paketo are error stubs | `core/crates/oxploy-jobs/src/build.rs:553` |
| Caddy is only used during setup | `core/crates/oxploy-cli/src/setup.rs:23` |
| Rollback rows are never created by deploys | `core/crates/oxploy-api/src/routers/rollbacks.rs:69` |
| Vault providers can be stored, but nothing reads secrets at deploy | `core/crates/oxploy-domain/src/env.rs:44` |
| `remote_servers_only` is stored and never enforced | `core/crates/oxploy-infra/src/db/services/infra.rs:1093` |
| CI is disabled | `.github/workflows/ci.yml.bak` |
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
- **The admin UI was typechecked and unit-tested, not clicked through.**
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

The old docs said "81/81 audit items resolved", "complete Dokploy feature parity", and "local and SSH-remote deploy working". Bugs 1 to 6 above contradict those claims. The old docs are still in git history, if needed: `git log -- docs/master-plan.md`.

These still need attention outside this repo:

- `~/ps/oxploy` holds 2 stashes that exist nowhere else (P00.S07). Do not delete that folder until they are pushed.
- The old checkout shows ` D dokploy`, because Dokploy moved to `ref/dokploy` as you asked.
