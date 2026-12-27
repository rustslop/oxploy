# P25 — Edge rules and traffic protection

**Depends on:** P18

**Goal:** control and protect traffic before it reaches an app. All of this comes from Temps.

**Scope:** see [O-6](../decisions.md#open-decisions). These come after 1.0.

**Design limit:** Temps runs its own Rust proxy on the request path. Oxploy uses Traefik or Caddy ([D-08](../decisions.md#locked-decisions)). See [O-8](../decisions.md#open-decisions): the default is to enforce through the proxies' forward-auth hook, and to measure the added latency first.

**Done means:** an app can be put behind rules, an IP or country allow-list, a proof-of-work challenge during an attack, and an SSO gate, with no app changes.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| EDG-001 | Edge rules: match a request, then allow, block, redirect or rewrite | T | ✅ | Implemented in `c2d5ab70`..`137f3126`: pure evaluator + validation + dry run (`oxploy-domain/src/edge.rs`, `routers/edge.rs`), forward-auth hook in both renderers. Hardened in `cf961167`/`90131dd7` (verify/p25b): `X-Oxploy-Rewrite-Headers` is copied to the origin (Caddy/Traefik). 2026-12-17 (verify/p25c, `de5903ea` base): controllable test/ops fault injection (`edge_settings.fault_inject=load_error`, migration `m20261216_000010`) proves fail-open (200 through) / fail-closed (503) live through the proxy hook in `edge_rules` e2e; hook latency sample printed `p50=9.95ms p99=12.51ms` (40 proxied requests, live rules) — under the 500ms DinD regression guard; evaluator budget p99 < 10ms enforced by `evaluator_latency_budget` (O-8). Proven live: `just e2e edge_rules` PASS 34/0 (CI 49959832383, tip `de5903ea`; also 49952882418/49955325284/49957994409 green for edge_rules). Honest limit: O-8 forward-auth cannot do proxy path rewrite (rewrite is header-delivered by design). | — |
| EDG-002 | IP and country access control | T | ✅ | Implemented with EDG-001: `ip in_cidr` and GeoIP country/continent/ASN/hosting facts from a user-provided CSV (`GeoTable`, per-project `geoip_path`). Proven live: `just e2e edge_rules` (CI 49888561094, tip `90131dd7`) — dry-run country evaluation and live country block (451) against a real operator GeoIP CSV file, plus live path/IP rule enforcement. Operator-supplied GeoIP file is by design (license; plan S01). | — |
| EDG-003 | Attack mode: proof-of-work challenge | T | ✅ | Implemented in `c2d5ab70`/`137f3126`: signed visitor-bound challenges, clearance cookie, challenge page + solve endpoints (`oxploy-domain/src/shield.rs`). Replay-from-another-visitor proven in domain tests. Proven live: `just e2e attack_mode` (CI 49888561094, tip `90131dd7`) — unsolved 401, solved reaches the app, replayed clearance from another visitor fails. | — |
| EDG-004 | Block known exploit signatures | T | ✅ | Implemented in `c2d5ab70`/`137f3126`: 37-entry catalogue, per-project off/log_only/block, hits recorded (off by default). Proven live: `just e2e edge_rules` (CI 49888561094, tip `90131dd7`) — block mode 403s the probe, log-only records the hit and allows. | — |
| EDG-005 | Access gate: login in front of any app | T | ✅ | Implemented in `137f3126`: panel-mode gate (panel session incl. SSO/OIDC providers, gate cookie via entry/handoff, email+group allow-list, sign-out endpoint) enforced by the edge hook. Proven live: `just e2e access_gate` (CI 49888561094, tip `90131dd7`) — anonymous redirect to sign-in, full HTTP return trip (entry → panel gate-return → app-host handoff → gate cookie → app access), allow-list deny/allow, and forged Cloudflare JWT refused. | — |
| EDG-006 | Cloudflare Access integration | T | ✅ | Implemented in `137f3126`: RS256 JWT verified against the team JWKS (cached), audience pinned, email/groups allow-list (`routers/access_gate.rs`). Forged/wrong-audience/expired/tampered/unknown-kid refused by real-keypair unit tests; positive verify proven by a local loopback JWKS stand-in unit test exercising the real fetch+verify path (`cf_verify`, loopback-only). Proven live: `just e2e access_gate` (CI 49888561094, tip `90131dd7`) refuses a forged `Cf-Access-Jwt-Assertion` through the proxy. No live Cloudflare team in CI (external account); stand-in covers the code path. | — |
| EDG-007 | Delivery profiles: choose how traffic reaches each domain | T | ✅ | Implemented in `137f3126`/`fd9f4820`: per-domain `direct`/`tunnel`/`connector` with a working check (DNS resolution, tunnel configured, custom upstream probe); tunnel refuses with 422 until the server tunnel is enabled. Proven live: `just e2e delivery_profiles` (CI 49888561094, tip `90131dd7`) — switching direct↔connector keeps the domain serving. DNS is not re-pointed by the switch (operator-owned record, same as DNS-008, by design). | — |
| EDG-008 | Ingress connectors beyond Cloudflare Tunnel | T | 🟡 | Implemented probes 2026-12-18 (with EDG-007): Tailscale runs `tailscale funnel status` on the target server through `ServerContext` and reports `ok`, `not_configured` or `warning` with the reason; ngrok reads the target server's local agent API (`OXPLOY_NGROK_API_BASE`, default `http://127.0.0.1:4040/api/tunnels`) and parses running tunnels, no tunnels, unreachable, invalid JSON and missing curl/wget. Verified on a Debian 13 testbed: `delivery_profiles` PASS 33/0 (log sha256 4a92330a487248100d72e70a706f72fb5841f656cf77cf2f01b11f219edf8723) — both connectors report `ok` for active local agents and `not_configured` when absent instead of `unchecked`; direct↔connector switches keep the domain serving and the asset cache checks pass. Honest external gap: live vendor cloud integration with a real Tailscale Funnel or ngrok agent on an external host is not proven on this VPS; local stand-ins prove the panel-side probe/parse/status path, not a real vendor account/agent. | P25.S04 |
| EDG-009 | Asset cache per project | T | ✅ | Implemented in `137f3126`/`fd9f4820`: per-project cache switch and TTL, purge endpoint, purge-on-deploy bumping `cache_version`, and the panel cache handler `/api/v1/edge/cache` (per-project+version+host+URI in-memory cache, `X-Oxploy-Cache: HIT/MISS/BYPASS`, edge decision first, loop-safe origin fetch). Verified 2026-12-17 on native Docker CI: `delivery_profiles` PASS 29/0 in workflow run 50006167109 (`verify/p25d` at de944d16): a Traefik static-asset request reaches the app with `X-Oxploy-Cache-Version` and returns `X-Oxploy-Cache: MISS`; the second request is a cached `HIT` with the same stored body; manual purge bumps `cache_version` and the next request is a `MISS`; a redeploy bumps it again and the next request is a `MISS`. Fixes on the same branch: Traefik v3 rule uses separate `Method(GET)` and `Method(HEAD)` matchers and `HeaderRegexp`; the cache handler recovers the original asset path from the replacePath `X-Replaced-Path` header; origin fetch sends cache version headers. | — |
| EDG-010 | Access-gate logins end with sign-out, ban or removal | T | 🟡 | Implemented in `f8341fd48`, not yet verified on a clean install. Tests: `the_gate_cookie_ends_with_the_panel_session`. Ban, removal and idle expiry have no test. | P25.S05 |

## Steps

### P25.S01 — Rule engine and access control
- **Features:** EDG-001, EDG-002
- **Depends on:** P18.S07
- **Do:** Settle [O-8](../decisions.md#open-decisions) with a recorded latency test. Add a pure rule evaluator with validation on write, a dry-run endpoint, and a plain-English description of each rule. Temps' `temps-edge-rules` crate may be reused with attribution. Country lookups use a GeoIP file the user provides, because of its license.
- **Acceptance:** Dry run and live decisions always match on a fixture set. Added latency is under the recorded budget at p99. A bad rule gets `422`. A failing rule service follows the chosen fail-open or fail-closed setting.
- **Verify:** `just e2e edge_rules`
- **Implemented:** 2026-12-16 in `c2d5ab70`..`7ba26d8f`; hardened verify/p25b (`90131dd7`) and verify/p25c (fault injection + latency sample). Verified: `just e2e edge_rules` PASS 34/0 (CI 49959832383, tip `de5903ea`, 2026-12-17; also 49952882418/49955325284/49957994409 green for edge_rules) incl. fail-open/fail-closed fault injection and hook latency `p50=9.95ms p99=12.51ms` (40 proxied requests). EDG-001/EDG-002 ✅.
- **Size:** L

### P25.S02 — Attack mode and signatures
- **Features:** EDG-003, EDG-004
- **Depends on:** P25.S01
- **Do:** Issue signed proof-of-work challenges that need no database. A solved challenge earns a clearance cookie bound to the environment and visitor. Add a table of known exploit paths that can block, or log only. Off by default.
- **Acceptance:** A browser passes the challenge and reaches the app. A script that does not solve it does not. A replayed token from another visitor fails. A known exploit path is blocked. Log-only mode logs and allows.
- **Verify:** `just e2e attack_mode`
- **Implemented:** 2026-12-16 in `c2d5ab70`..`7ba26d8f`. Verified 2026-12-17: `delivery_profiles` PASS 29/0 in run 50006167109 (`verify/p25d` at de944d16), covering EDG-007/EDG-009; EDG-008 keeps its external Tailscale/ngrok account blocker.
- **Size:** L

### P25.S03 — Access gate
- **Features:** EDG-005, EDG-006
- **Depends on:** P25.S01, P14.S01
- **Do:** Put an Oxploy login, or an OIDC provider, in front of any app, with an allow-list of users or groups. Validate Cloudflare Access JWTs as another option. Add sign-out across gated apps.
- **Acceptance:** An unauthenticated request redirects to login. A user outside the list gets `403`. A forged Access JWT is refused.
- **Verify:** `just e2e access_gate`
- **Implemented:** 2026-12-16 in `c2d5ab70`..`7ba26d8f`. Verification (the Verify command above) is dispatched in CI; rows stay 🟡 until it passes. Progress 2026-12-18: `delivery_profiles` PASS 33/0 on a Debian 13 testbed (log sha256 4a92330a487248100d72e70a706f72fb5841f656cf77cf2f01b11f219edf8723) covering the new Tailscale Funnel and ngrok local-agent probes with local stand-ins; EDG-008 stays yellow only for a live external vendor account/agent.
- **Size:** M

### P25.S04 — Delivery and caching
- **Features:** EDG-007, EDG-008, EDG-009
- **Depends on:** P25.S01
- **Do:** Add a delivery choice per domain: direct, tunnel, or another connector, with a check that shows whether it works. Add per-project asset caching with purge on deploy.
- **Acceptance:** Switching a domain between direct and tunnel keeps it serving. A cached asset is served from the cache, and a deploy purges it.
- **Verify:** `just e2e delivery_profiles`
- **Implemented:** 2026-12-16 in `c2d5ab70`..`7ba26d8f`. Verification (the Verify command above) is dispatched in CI; rows stay 🟡 until it passes.
- **Size:** L

### P25.S05 — Revocable access-gate sessions
- **Features:** EDG-010
- **Depends on:** P25.S03
- **Do:** Check the user and session behind the gate cookie, or keep it short and renewable.
- **Acceptance:** After sign-out or a ban the next request is refused.
- **Verify:** `cargo test -p oxploy-api gate`
- **Size:** S
- **Implemented:** 2026-12-25 (`f8341fd48`). Verification is deferred to the final pass (D-21).
