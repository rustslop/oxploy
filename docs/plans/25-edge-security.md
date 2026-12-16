# P25 — Edge rules and traffic protection

**Depends on:** P18

**Goal:** control and protect traffic before it reaches an app. All of this comes from Temps.

**Scope:** see [O-6](../decisions.md#open-decisions). These come after 1.0.

**Design limit:** Temps runs its own Rust proxy on the request path. Oxploy uses Traefik or Caddy ([D-08](../decisions.md#locked-decisions)). See [O-8](../decisions.md#open-decisions): the default is to enforce through the proxies' forward-auth hook, and to measure the added latency first.

**Done means:** an app can be put behind rules, an IP or country allow-list, a proof-of-work challenge during an attack, and an SSO gate, with no app changes.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| EDG-001 | Edge rules: match a request, then allow, block, redirect or rewrite | T | 🟡 | Implemented in `c2d5ab70`..`137f3126`: pure evaluator + validation + dry run (`oxploy-domain/src/edge.rs`, `routers/edge.rs`), forward-auth hook in both renderers. Domain tests green locally (381). Proven live: `just e2e edge_rules` passes (CI run 49743832817). Gap: rewrite headers reach the app as `X-Oxploy-Rewrite-*` (no proxy path rewrite exists in Traefik/Caddy forward-auth) | P25.S01 |
| EDG-002 | IP and country access control | T | 🟡 | Implemented with EDG-001: `ip in_cidr` and GeoIP country/continent/ASN/hosting facts from a user-provided CSV (`GeoTable`, per-project `geoip_path`). Proven: dry-run country + live path rules in `just e2e edge_rules` (CI run 49743832817). Gap: live country matching needs the operator's GeoIP file | P25.S01 |
| EDG-003 | Attack mode: proof-of-work challenge | T | 🟡 | Implemented in `c2d5ab70`/`137f3126`: signed visitor-bound challenges, clearance cookie, challenge page + solve endpoints (`oxploy-domain/src/shield.rs`). Replay-from-another-visitor proven in domain tests. Proven live: `just e2e attack_mode` passes (CI run 49743832817) — unsolved 401, solved reaches the app, replayed clearance from another visitor fails | P25.S02 |
| EDG-004 | Block known exploit signatures | T | 🟡 | Implemented in `c2d5ab70`/`137f3126`: 37-entry catalogue, per-project off/log_only/block, hits recorded. Proven live in `just e2e edge_rules` (CI run 49743832817): block mode 403s the probe, log-only records the hit and allows | P25.S02 |
| EDG-005 | Access gate: login in front of any app | T | 🟡 | Implemented in `137f3126`: panel-mode gate (panel session incl. its SSO/OIDC providers, gate cookie via entry/handoff, email + group allow-list, sign-out endpoint) enforced by the edge hook. Proven live: `just e2e access_gate` passes (CI run 49743832817) for the deny/allow and forged-JWT paths through the proxy; the full browser return trip (login → gate-return → handoff) is unit-covered only | P25.S03 |
| EDG-006 | Cloudflare Access integration | T | 🟡 | Implemented in `137f3126`: RS256 JWT verified against the team JWKS (cached), audience pinned, email/groups allow-list, forged tokens refused with 403 (`routers/access_gate.rs`, real-keypair tests). Gap: no live Cloudflare team in CI; e2e proves the forged-token path only (positive path is unit-proven with a real RSA keypair) | P25.S03 |
| EDG-007 | Delivery profiles: choose how traffic reaches each domain | T | 🟡 | Implemented in `137f3126`/`fd9f4820`: per-domain `direct`/`tunnel`/`connector` with a working check (DNS resolution, tunnel configured, custom upstream probe); tunnel refuses with 422 until the server tunnel is enabled. Gap: switching does not re-point DNS by itself (the record at the provider is the operator's, as with DNS-008); proven by `just e2e delivery_profiles` (CI run 49743832817) | P25.S04 |
| EDG-008 | Ingress connectors beyond Cloudflare Tunnel | T | 🟡 | Implemented with EDG-007: connector kinds `cloudflare_tunnel`, `tailscale`, `ngrok`, `custom` (custom upstream probed; tailscale/ngrok reported `unchecked` — Oxploy cannot probe another vendor's agent from the panel). Gap: no live Tailscale/ngrok connector in CI | P25.S04 |
| EDG-009 | Asset cache per project | T | 🟡 | Implemented in `137f3126`/`fd9f4820`: per-project cache switch + TTL, purge endpoint and purge-on-deploy bump `cache_version`; static assets carry `X-Oxploy-Cache-Version`/`-Control` to the origin through the hook. Gap: neither Traefik nor Caddy caches assets, so browser/CDN caching depends on the app honouring the origin headers — no proxy-level cached-hit proof exists | P25.S04 |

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
