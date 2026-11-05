# P25 — Edge rules and traffic protection

**Depends on:** P18

**Goal:** control and protect traffic before it reaches an app. All of this comes from Temps.

**Scope:** see [O-6](../decisions.md#open-decisions). These come after 1.0.

**Design limit:** Temps runs its own Rust proxy on the request path. Oxploy uses Traefik or Caddy ([D-08](../decisions.md#locked-decisions)). See [O-8](../decisions.md#open-decisions): the default is to enforce through the proxies' forward-auth hook, and to measure the added latency first.

**Done means:** an app can be put behind rules, an IP or country allow-list, a proof-of-work challenge during an attack, and an SSO gate, with no app changes.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| EDG-001 | Edge rules: match a request, then allow, block, redirect or rewrite | T | ❌ | `ref/temps/crates/temps-edge-rules/src/lib.rs` | P25.S01 |
| EDG-002 | IP and country access control | T | ❌ | `ref/temps/crates/temps-proxy`. PRX-008 is an IP allow-list only | P25.S01 |
| EDG-003 | Attack mode: proof-of-work challenge | T | ❌ | `ref/temps/crates/temps-shield/src/lib.rs`, `ref/temps/crates/temps-captcha-wasm`, `ref/temps/docs/features/attack-mode/page.mdx` | P25.S02 |
| EDG-004 | Block known exploit signatures | T | ❌ | `ref/temps/crates/temps-signatures/src/lib.rs` | P25.S02 |
| EDG-005 | Access gate: login in front of any app | T | ❌ | `ref/temps/crates/temps-ingress`. Extends PRX-018 forward auth | P25.S03 |
| EDG-006 | Cloudflare Access integration | T | ❌ | `ref/temps/crates/temps-ingress` | P25.S03 |
| EDG-007 | Delivery profiles: choose how traffic reaches each domain | T | ❌ | `ref/temps/crates/temps-dns` | P25.S04 |
| EDG-008 | Ingress connectors beyond Cloudflare Tunnel | T | ❌ | `ref/temps/crates/temps-ingress`. DNS-008 covers the tunnel | P25.S04 |
| EDG-009 | Asset cache per project | T | ❌ | `ref/temps/crates/temps-deployments` | P25.S04 |

## Steps

### P25.S01 — Rule engine and access control
- **Features:** EDG-001, EDG-002
- **Depends on:** P18.S07
- **Do:** Settle [O-8](../decisions.md#open-decisions) with a recorded latency test. Add a pure rule evaluator with validation on write, a dry-run endpoint, and a plain-English description of each rule. Temps' `temps-edge-rules` crate may be reused with attribution. Country lookups use a GeoIP file the user provides, because of its license.
- **Acceptance:** Dry run and live decisions always match on a fixture set. Added latency is under the recorded budget at p99. A bad rule gets `422`. A failing rule service follows the chosen fail-open or fail-closed setting.
- **Verify:** `just e2e edge_rules`
- **Size:** L

### P25.S02 — Attack mode and signatures
- **Features:** EDG-003, EDG-004
- **Depends on:** P25.S01
- **Do:** Issue signed proof-of-work challenges that need no database. A solved challenge earns a clearance cookie bound to the environment and visitor. Add a table of known exploit paths that can block, or log only. Off by default.
- **Acceptance:** A browser passes the challenge and reaches the app. A script that does not solve it does not. A replayed token from another visitor fails. A known exploit path is blocked. Log-only mode logs and allows.
- **Verify:** `just e2e attack_mode`
- **Size:** L

### P25.S03 — Access gate
- **Features:** EDG-005, EDG-006
- **Depends on:** P25.S01, P14.S01
- **Do:** Put an Oxploy login, or an OIDC provider, in front of any app, with an allow-list of users or groups. Validate Cloudflare Access JWTs as another option. Add sign-out across gated apps.
- **Acceptance:** An unauthenticated request redirects to login. A user outside the list gets `403`. A forged Access JWT is refused.
- **Verify:** `just e2e access_gate`
- **Size:** M

### P25.S04 — Delivery and caching
- **Features:** EDG-007, EDG-008, EDG-009
- **Depends on:** P25.S01
- **Do:** Add a delivery choice per domain: direct, tunnel, or another connector, with a check that shows whether it works. Add per-project asset caching with purge on deploy.
- **Acceptance:** Switching a domain between direct and tunnel keeps it serving. A cached asset is served from the cache, and a deploy purges it.
- **Verify:** `just e2e delivery_profiles`
- **Size:** L
