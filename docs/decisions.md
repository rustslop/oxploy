# Decisions

Locked decisions are settled, with the reason written down. Change one only by editing this file in the same PR as the code that changes it. Open decisions each have a default, so they block nothing.

## Open decisions

These are yours to make. Work proceeds on the default until you say otherwise.

| ID | Question | Default | Why it matters | Affects |
|---|---|---|---|---|
| **O-1** | Which license? | **Apache-2.0 only** | P00.S02 applied the default: `LICENSE` and `NOTICE` exist and `core/Cargo.toml` declares `Apache-2.0`. Much of the code was translated from Apache-2.0 Dokploy files, and that does not sit cleanly with also offering MIT | P00.S02 |
| **O-2** | Build Stripe billing and license keys? | **No.** Delete the stubs at 1.0 | They only matter for a hosted service or for selling features. Both upstreams built them for their own businesses | P19.S01 |
| **O-3** | Build canvas views and traffic charts? | **No, not for 1.0.** The data arrives in P12 | They conflict with your dead-simple frontend instruction | P19.S02 |
| **O-4** | Run GitHub Actions runners? | **No, not for 1.0** | Running untrusted CI on deploy hosts is a security decision of its own | P19.S03 |
| **O-6** | Should Temps' non-deployment products ship in 1.0? | **No.** They follow 1.0, in P23 to P26 | Analytics, session replay, error tracking, email, sandboxes and an AI gateway are each a product. Temps labels many of them Beta or Experimental itself. Putting them in 1.0 would delay a platform that does not yet deploy | P23, P24, P25, P26 |
| **O-7** | Where do analytics, traces and logs live? | **Postgres first**, with partitioned tables and a size cap | High-volume events may outgrow Postgres. Temps uses ClickHouse. A second store breaks the simple install, so measure before adding one | P23.S01. Load harness: `scripts/otel_load_harness.py` (reproducible). Recorded 2026-12-17 in the `otel_ingest` e2e on native Docker (workflow run 49995252579): 2000 spans over 20 OTLP/JSON batches accepted in 0.425 s (4702.2 spans/s) against a live panel and Postgres, alongside budget 429 and retention checks. This is a short burst, not sustained staging load: measure on staging before raising defaults. |
| **O-8** | How do edge rules run on the request path? | **Forward-auth hook** on Traefik and Caddy | Temps runs its own proxy. Writing one replaces D-08. A hook adds latency per request, so measure it first | P25.S01 |

**O-8, recorded measurement (P25.S01, 2026-12-16; fault-injection e2e added 2026-12-17):** forward-auth hook on both proxies, answering from the panel on the shared network (`oxploy-panel:3000`), like the TLS ask endpoint (DOM-016). The evaluator budget is **p99 < 10 ms per evaluation with 100 rules** — enforced by `oxploy-domain`'s `evaluator_latency_budget` test (100 rules, 2000 samples; it prints `p50`/`p99` and fails above the budget). The full hook adds one Docker-network round trip per protected request on top of that; `just e2e edge_rules` measures 40 proxied requests through the live hook and prints `edge hook latency ... p50=... p99=...` (asserted p99 < 500 ms in the DinD e2e harness as a regression guard; the evaluator-only number is the 10 ms budget). Projects without edge configuration carry no hook at all. Fail-open/fail-closed is a per-project setting (default fail-open), and the fault-injection setting `fault_inject=load_error` (test/ops) makes the hook behave as if the rule service failed so `just e2e edge_rules` proves both paths live (fail-open => 200 through, fail-closed => 503).

## Locked decisions

### D-01: `master` is the base
`master` has the later fixes and security work. The 4 commits on `implementation` and 2 local stashes go through a reviewed salvage list. **Why:** the branches diverged in May, and merging blind would undo September's fixes. See P00.S07.

### D-02: Scope is all six reference projects, with no paid tiers
The product is the union of the Dokploy, Coolify, Komodo, Pier, Temps and Ployer feature sets, in one Rust binary, with every feature available to everyone. This is no longer a 1:1 port. 1.0 is Dokploy, Coolify, and the deployment features of the Rust projects. Larger additions follow 1.0 in P20 to P26. Coverage is measured by [the coverage map](status/upstream-coverage.md). **Why:** this is the goal you set. Paid gates exist upstream to fund those companies, and nothing here needs them.

### D-03: The frontend stays dead simple
Keep the existing Svelte SPA. Drop the 1:1 Dokploy visual parity rule and its screenshot gate. New features get one table and one form from shared components, with no new dependencies. **Why:** it builds and works today, so rewriting it would waste time. The parity rule was the reason it grew so large. HTMX (Pier) was considered, and rejected: a rewrite buys nothing right now. Rules are in [P17](plans/17-frontend.md).

### D-04: SSH first, agent optional
Remote servers are controlled over SSH with no agent required. An optional `oxploy-agent` handles metrics, because polling over SSH does not scale and push works through NAT. **Why:** Dokploy and Coolify both work this way, so adding a server stays simple. Komodo's always-on agent and Pier's agent are a cleaner design at scale, but they make every server install a dependency, and neither upstream needs that.

### D-05: Every remote operation goes through `ServerContext`
`ServerContext::resolve(db, server_id)` is the only way to reach Docker, a shell or files. It returns an error when a server cannot be resolved, and never falls back to local. `state.docker` is removed from routers. **Why:** today's silent wrong-host deploy comes from having 124 direct local calls. Making the mistake not compile is stronger than a code-review rule.

### D-06: A Postgres table is the job queue
Add a `job` table, claimed with `FOR UPDATE SKIP LOCKED`, with heartbeats and one status transition function. Remove `apalis`. **Why:** `apalis` is an unused dependency on `master`. The `implementation` branch needed a 1,073-line custom backend to fit it. A table is about 500 lines, has no new infrastructure, and can be inspected with SQL. Coolify's deployment queue is also a table. Redis was rejected, because it adds a service to install.

### D-07: Two runtime targets, as an enum
`RuntimeTarget::{Swarm, Standalone}`, chosen per server, using `match`. Swarm stays the default until Standalone passes the same E2E suite, then gets reconsidered. Databases stay as plain containers on both for now, as they run today. **Why:** Dokploy needs Swarm features, and Coolify's plain Docker model is simpler for one server. Users need both. Kubernetes is out of scope.

### D-08: Traefik by default, Caddy equal, proxy optional
Both go through the `ReverseProxy` trait on the deploy path, chosen per server. `None` means bring your own. An option a proxy cannot do returns `422`; it is never silently ignored. **Why:** Coolify supports both, and Caddy is currently only a setup option.

### D-09: PostgreSQL for the control plane
Postgres only, in production and in integration tests. **Why:** 21 migrations and locking use Postgres behaviour, and the SQLite test harness has already hidden real migration drift. SQLite (Pier) gives lovely idle numbers, but moving now would be a large rewrite for no user-visible feature.

### D-10: One template engine, two formats
`oxploy-templates` reads Dokploy blueprints and Coolify magic-variable compose files. The Apache-2.0 Coolify catalog is vendored with attribution, so it works offline. The Dokploy registry is fetched and cached. Pier's AGPL templates are not used. **Why:** users get about 350 services on day one, with no network dependency for the bundled ones.

### D-11: Licensing rules for reference code
See [references](references.md). Apache and MIT code may be reused with attribution in `NOTICE`. GPL and AGPL projects are ideas only.

### D-12: Clean-room rule for Dokploy `/proprietary`
Features in Dokploy's `/proprietary` directories (SSO, SCIM, custom roles, audit logs, whitelabel, license keys, forward auth) may be built, but only from public behaviour, RFCs and our own design. Nobody translates that source. Existing code citing it gets reviewed in P00.S05. **Why:** that code is source-available, not open source, and the old docs told people to translate files mechanically.

### D-13: The API does not lie
No endpoint returns fake success. Unimplemented work returns `501` problem+json. A failed test returns a failure status. Request types reject unknown fields. **Why:** several silent failures found in this audit came from 200 responses for work that did not happen.

### D-14: Status needs evidence
See [Status rules](README.md#how-status-is-decided). A feature is ✅ only with real evidence. **Why:** earlier docs claimed "81/81 resolved" and "complete parity" while a clean install could not deploy.

### D-15: Oxploy names only at runtime
No `dokploy-network`, `DokployPath` or `/etc/dokploy`. There is no installed base to migrate before 1.0. **Why:** the half-finished rename is what caused the network bug that blocks clean installs.

### D-16: Forward-only migrations
Migrations only move forward. Rollback means restoring the pre-update backup. **Why:** a down migration that is never tested is worse than none.

### D-17: REST API, generated OpenAPI
`/api/v1` REST with JSON, RFC 9457 errors, and an OpenAPI document generated from the code. We do not copy the Dokploy or Coolify API shapes. **Why:** the document drives the admin's types, and the importers in P18 handle migration from those APIs.

### D-19: Build Komodo-style automation after 1.0
Procedures, scripted actions and Git-based resource sync are in scope, in P20. They need a stable resource model, which 1.0 provides. **Why:** you asked for the Rust projects' features. Neither Dokploy nor Coolify has these, so they should not delay parity.

### D-18: Keep the Rust stack
Axum, SeaORM, bollard, git2 (plus the `git` CLI for LFS), russh, tokio-cron-scheduler. Remove only `apalis`. Update the toolchain each quarter. **Why:** all are in use and working, and changing them buys no feature.

### D-20: A dead lint allowance inside a frozen migration stays
A migration that the sha256 ledger `core/crates/oxploy-infra/tests/migrations-append-only.txt` records is not changed to remove a lint allowance that silences nothing. Frozen history wins, and the exception is pinned by a test that counts the allowances of the files the ledger lists, so that it cannot grow quietly. **Why:** decided on 2026-11-29 for the one outer allowance P00.S21 found (REP-037). Editing a frozen file to tidy an attribute trades a verified ledger for a cosmetic gain. The inner allowances of REP-032 are the same question and have their own row and step, REP-032 and P00.S19.

### D-21: Implement first, verify at the end
Until the first full verification pass, every remaining step is implemented before any of them is verified. A step is accepted when its Do text is implemented, the whole workspace compiles with every test target and passes clippy, and its rows say 🟡 "implemented, not yet verified". The verification pass then takes the implemented steps in plan order: the failing test from the Acceptance line, the Verify command on the real thing, and the fix. ✅ keeps its meaning. **Why:** the owner decided this on 2026-12-02, after nine days in which the sweep closed about 30 steps and did not move the scoreboard, 170 of 585 reference features before and after. Most of that time went into proving test infrastructure on an emulated Docker host, where one smoke run takes 17 to 30 minutes and a step ran it five or more times. Implementing first makes the missing work visible sooner. The cost is known: a bug in an early step is found later, on top of the steps built over it, so the hard debugging moves into the verification pass.

### D-22: MPL-2.0 dependencies are allowed
MPL-2.0 is on the `cargo-deny` licence allowlist in `core/deny.toml`, because the passkey crates (`webauthn-rs`, `webauthn-rs-core`, `webauthn-rs-proto`, `webauthn-attestation-ca`, `base64urlsafedata`) carry it. **Why:** the owner decided this on 2026-12-10: the product as a whole is open source, and MPL-2.0 is file-level copyleft, so a dependency under it does not copyleft the whole product. OpenSSL stays absent: nothing in the tree carries it, so allowing it would be an unused allowance.

### D-23: chrono and chrono-tz stay, unmaintained advisories ignored with reasons
chrono (RUSTSEC-2026-0543) and chrono-tz (RUSTSEC-2026-0555) are unmaintained with no patched release, so both advisories are ignored in `core/deny.toml` and `core/.cargo/audit.toml` with written reasons (P18.S09, 2026-12-11). **Why:** replacing them is a workspace-wide refactor, not a version bump — `chrono::DateTime<Utc>` and `chrono_tz::Tz` appear across oxploy-jobs (timezone, catchup, backup_safety, scheduler), oxploy-api, oxploy-cli, oxploy-providers and oxploy-notifications, and the `time` crate (already in the tree) has no time-zone database while `jiff` is a different API entirely. Unmaintained is not vulnerable: both advisories are informational with no CVE and no fixed version to move to. The concrete risk is stale tzdata in chrono-tz's compiled-in database. Revisit at the quarterly toolchain update (docs/README.md): if chrono/chrono-tz gain a maintainer or a patched release, or if jiff migration becomes cheap, replace; until then the ignores carry this reason and are pinned exactly by `supply_chain_tests.rs`.

### D-24: Scripted actions run Python 3 (stdlib client) or `sh` in an isolated container
A scripted action (AUT-003, P20.S02) runs in a throwaway Docker container with CPU, memory and PID limits, holding a short-lived API token scoped `read`/`write`/`deploy` (never `root`) for the action owner's user; the token row is deleted when the run ends and expires on its own as a backstop. The runtime choice, made in the same change as the feature as P20.S02 asks: **`python` (the default) or `sh`**, in `python:3.12-alpine` or `alpine:3.20` unless the action names another image. **Why:** Python's standard library (`urllib`) calls the REST API with no installs, so the small generated client (`client.get/post/patch/delete` against `OXPLOY_API_URL` with `OXPLOY_TOKEN`) works in a bare image; `sh` covers shell-shaped automations against the same env contract. Node/Deno were rejected for this step: pulling a JS runtime and a package install into every run costs image size and network for scripts whose job is calling our own API, and the panel's own stack is Rust, so there is no in-repo JS to reuse. A runaway script is killed at its wall-clock limit and its container removed with the output kept on the run. Revisit if users need npm-based actions; that would be a new runtime entry, not a change to the token or limits model.
