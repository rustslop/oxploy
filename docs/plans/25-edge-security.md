# P25 — Edge rules and traffic protection

**Depends on:** P18

**Goal:** control and protect traffic before it reaches an app. All of this comes from Temps.

**Scope:** see [O-6](../decisions.md#open-decisions). These come after 1.0.

**Design limit:** Temps runs its own Rust proxy on the request path. Oxploy uses Traefik or Caddy ([D-08](../decisions.md#locked-decisions)). See [O-8](../decisions.md#open-decisions): the default is to enforce through the proxies' forward-auth hook, and to measure the added latency first.

**Done means:** an app can be put behind rules, an IP or country allow-list, a proof-of-work challenge during an attack, and an SSO gate, with no app changes.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| EDG-001 | Edge rules: match a request, then allow, block, redirect or rewrite | T | 🟡 | Implemented in `c2d5ab70`..`137f3126`: pure evaluator + validation + dry run (`oxploy-domain/src/edge.rs`, `routers/edge.rs`), forward-auth hook in both renderers. Hardened in `cf961167`/`90131dd7` (verify/p25b): `X-Oxploy-Rewrite-Headers` is copied to the origin (Caddy/Traefik). Proven live: `just e2e edge_rules` passes (CI 49888561094, tip `90131dd7`; check/test/admin 49869287397 green) incl. bad rule 422, dry-run/live block+allow match, rewrite headers reaching the origin, and live country match against an operator GeoIP CSV. 2026-12-17 (verify/p25c): added controllable test/ops fault injection (`edge_settings.fault_inject=load_error`, migration `m20261216_000010`) and extended `edge_rules` e2e to prove fail-open (200 through) / fail-closed (503) live through the proxy hook, plus a 40-request hook latency sample printed/asserted (p99 < 500ms DinD guard; evaluator budget p99 < 10ms remains enforced by `evaluator_latency_budget` domain test). O-8 updated with budget/method. Gaps: O-8 forward-auth cannot do proxy path rewrite (rewrite is header-delivered by design, honest); CI proof of this tip not run yet. | P25.S01 |
| EDG-002 | IP and country access control | T | ✅ | Implemented with EDG-001: `ip in_cidr` and GeoIP country/continent/ASN/hosting facts from a user-provided CSV (`GeoTable`, per-project `geoip_path`). Proven live: `just e2e edge_rules` (CI 49888561094, tip `90131dd7`) — dry-run country evaluation and live country block (451) against a real operator GeoIP CSV file, plus live path/IP rule enforcement. Operator-supplied GeoIP file is by design (license; plan S01). | — |
| EDG-003 | Attack mode: proof-of-work challenge | T | ✅ | Implemented in `c2d5ab70`/`137f3126`: signed visitor-bound challenges, clearance cookie, challenge page + solve endpoints (`oxploy-domain/src/shield.rs`). Replay-from-another-visitor proven in domain tests. Proven live: `just e2e attack_mode` (CI 49888561094, tip `90131dd7`) — unsolved 401, solved reaches the app, replayed clearance from another visitor fails. | — |
| EDG-004 | Block known exploit signatures | T | ✅ | Implemented in `c2d5ab70`/`137f3126`: 37-entry catalogue, per-project off/log_only/block, hits recorded (off by default). Proven live: `just e2e edge_rules` (CI 49888561094, tip `90131dd7`) — block mode 403s the probe, log-only records the hit and allows. | — |
| EDG-005 | Access gate: login in front of any app | T | ✅ | Implemented in `137f3126`: panel-mode gate (panel session incl. SSO/OIDC providers, gate cookie via entry/handoff, email+group allow-list, sign-out endpoint) enforced by the edge hook. Proven live: `just e2e access_gate` (CI 49888561094, tip `90131dd7`) — anonymous redirect to sign-in, full HTTP return trip (entry → panel gate-return → app-host handoff → gate cookie → app access), allow-list deny/allow, and forged Cloudflare JWT refused. | — |
| EDG-006 | Cloudflare Access integration | T | ✅ | Implemented in `137f3126`: RS256 JWT verified against the team JWKS (cached), audience pinned, email/groups allow-list (`routers/access_gate.rs`). Forged/wrong-audience/expired/tampered/unknown-kid refused by real-keypair unit tests; positive verify proven by a local loopback JWKS stand-in unit test exercising the real fetch+verify path (`cf_verify`, loopback-only). Proven live: `just e2e access_gate` (CI 49888561094, tip `90131dd7`) refuses a forged `Cf-Access-Jwt-Assertion` through the proxy. No live Cloudflare team in CI (external account); stand-in covers the code path. | — |
| EDG-007 | Delivery profiles: choose how traffic reaches each domain | T | ✅ | Implemented in `137f3126`/`fd9f4820`: per-domain `direct`/`tunnel`/`connector` with a working check (DNS resolution, tunnel configured, custom upstream probe); tunnel refuses with 422 until the server tunnel is enabled. Proven live: `just e2e delivery_profiles` (CI 49888561094, tip `90131dd7`) — switching direct↔connector keeps the domain serving. DNS is not re-pointed by the switch (operator-owned record, same as DNS-008, by design). | — |
| EDG-008 | Ingress connectors beyond Cloudflare Tunnel | T | 🟡 | Implemented with EDG-007: connector kinds `cloudflare_tunnel`, `tailscale`, `ngrok`, `custom` (custom upstream probed; tailscale/ngrok reported `unchecked` — Oxploy cannot probe another vendor's agent from the panel). Proven live: custom connector stored/checked and domain keeps serving (`just e2e delivery_profiles`, CI 49888561094). Gap (exact blocker, 2026-12-17 verify/p25c inspection): no real Tailscale/ngrok probing exists because both require an external account/agent; Oxploy cannot probe them from the panel without that agent, so status stays honest `unchecked` (no fake vendor service/agent). A fake local CLI would not prove the real vendor integration. Blocker: external Tailscale/Cloudflare-ngrok account + running agent on a real host. | P25.S04 |
| EDG-009 | Asset cache per project | T | 🟡 | Implemented in `137f3126`/`fd9f4820`: per-project cache switch + TTL, purge endpoint and purge-on-deploy bump `cache_version`. 2026-12-17 (verify/p25c): added real proxy-level asset cache — Traefik/Caddy route static-asset requests to panel `/api/v1/edge/cache` which enforces the edge decision then serves/stores bodies in a per-project+version+host+URI in-memory cache (`X-Oxploy-Cache: HIT/MISS/BYPASS`), so cached hits do not reach the origin; purge/deploy bump version invalidates entries. `delivery_profiles` e2e extended to assert MISS then HIT (same body), MISS after purge, MISS after deploy, bypass when cache off, and MISS for a different project (no cross-project leakage). Not yet CI-verified at this tip. | P25.S04 |

## Steps

### P25.S01 — Rule engine and access control
- **Features:** EDG-001, EDG-002
- **Depends on:** P18.S07
- **Do:** Settle [O-8](../decisions.md#open-decisions) with a recorded latency test. Add a pure rule evaluator with validation on write, a dry-run endpoint, and a plain-English description of each rule. Temps' `temps-edge-rules` crate may be reused with attribution. Country lookups use a GeoIP file the user provides, because of its license.
- **Acceptance:** Dry run and live decisions always match on a fixture set. Added latency is under the recorded budget at p99. A bad rule gets `422`. A failing rule service follows the chosen fail-open or fail-closed setting.
- **Verify:** `just e2e edge_rules`
- **Implemented:** 2026-12-16 in `c2d5ab70`..`7ba26d8f`. Verification (the Verify command above) is dispatched in CI; rows stay 🟡 until it passes.
- **Size:** L

### P25.S02 — Attack mode and signatures
- **Features:** EDG-003, EDG-004
- **Depends on:** P25.S01
- **Do:** Issue signed proof-of-work challenges that need no database. A solved challenge earns a clearance cookie bound to the environment and visitor. Add a table of known exploit paths that can block, or log only. Off by default.
- **Acceptance:** A browser passes the challenge and reaches the app. A script that does not solve it does not. A replayed token from another visitor fails. A known exploit path is blocked. Log-only mode logs and allows.
- **Verify:** `just e2e attack_mode`
- **Implemented:** 2026-12-16 in `c2d5ab70`..`7ba26d8f`. Verification (the Verify command above) is dispatched in CI; rows stay 🟡 until it passes.
- **Size:** L

### P25.S03 — Access gate
- **Features:** EDG-005, EDG-006
- **Depends on:** P25.S01, P14.S01
- **Do:** Put an Oxploy login, or an OIDC provider, in front of any app, with an allow-list of users or groups. Validate Cloudflare Access JWTs as another option. Add sign-out across gated apps.
- **Acceptance:** An unauthenticated request redirects to login. A user outside the list gets `403`. A forged Access JWT is refused.
- **Verify:** `just e2e access_gate`
- **Implemented:** 2026-12-16 in `c2d5ab70`..`7ba26d8f`. Verification (the Verify command above) is dispatched in CI; rows stay 🟡 until it passes.
- **Size:** M

### P25.S04 — Delivery and caching
- **Features:** EDG-007, EDG-008, EDG-009
- **Depends on:** P25.S01
- **Do:** Add a delivery choice per domain: direct, tunnel, or another connector, with a check that shows whether it works. Add per-project asset caching with purge on deploy.
- **Acceptance:** Switching a domain between direct and tunnel keeps it serving. A cached asset is served from the cache, and a deploy purges it.
- **Verify:** `just e2e delivery_profiles`
- **Implemented:** 2026-12-16 in `c2d5ab70`..`7ba26d8f`. Verification (the Verify command above) is dispatched in CI; rows stay 🟡 until it passes.
- **Size:** L
