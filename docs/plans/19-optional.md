# P19 — Optional, decision-gated work

**Depends on:** P00, P01, P02, P03, P04, P05, P10, P11, P12, P17, P18

**Goal:** a place for upstream features that should not block 1.0, and that only make sense with a separate decision. Features from the Rust references now have their own plans: [P20](20-automation.md) to [P26](26-ai-sandboxes.md).

**Rule:** nothing here starts without a yes on the matching [open decision](../decisions.md#open-decisions). Upstream features here still count on the scoreboard as ❌, so the numbers stay honest.

**Owner decision, 2026-12-14:** no to all of them for now — billing and licensing (O-2), visual dashboards and traffic charts (O-3), GitHub Actions runners (O-4), translations, the cloud-only limits and the Kubernetes target. P19 stays post-1.0 and unbuilt; its eight features stay ❌ on purpose. The pass finishes P00–P18 first, then P20–P26.

## Feature status

### In Dokploy or Coolify

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| OPT-001 | Stripe billing | DC | ❌ | Not built: every endpoint answers 501 (`core/crates/oxploy-api/src/routers/billing.rs:22`). Only useful for a hosted service | P19.S01 |
| OPT-002 | License keys | D | ❌ | Not built: activation answers 501 (`core/crates/oxploy-api/src/routers/license.rs:144`). Pointless unless features are sold | P19.S01 |
| OPT-003 | Canvas views of projects and servers | CP | ❌ | Coolify `Dashboard/Canvas`, `ProjectCanvas`. Conflicts with the simple frontend | P19.S02 |
| OPT-004 | Traffic and fleet charts | C | ❌ | Coolify `Dashboard/TrafficAnalytics`. Data arrives in P12 | P19.S02 |
| OPT-005 | GitHub Actions runners | C | ❌ | Coolify `ProvisionGithubRunnerJob`, `GithubRunnerConfig` | P19.S03 |
| OPT-006 | Translations | CP | ❌ | Coolify `lang/`, Pier `ref/pier/crates/pier-core/locales`. English only until the UI settles | P19.S04 |
| OPT-007 | Cloud-only limits and subscription checks | DC | ❌ | Coolify `ServerLimitCheckJob`, `Subscription*` jobs; Dokploy `canCreateMoreServers` | P19.S01 |

### Not built by any reference

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| OPT-016 | Kubernetes target | O | ❌ | Komodo's roadmap lists it as undecided: `ref/komodo/roadmap.md`. Temps only imports from Kubernetes (DEV-009). See [D-07](../decisions.md#locked-decisions) | P19.S07 |

## Steps

### P19.S01 — Billing and licensing
- **Features:** OPT-001, OPT-002, OPT-007
- **Depends on:** P18.S07
- **Do:** Build only if [O-2](../decisions.md#open-decisions) is yes. Otherwise delete the stub routes and entities at 1.0, and record it here. Dokploy's license code is proprietary, so a clean-room rule applies.
- **Acceptance:** Either a working Stripe flow in test mode, or no billing code in the repo.
- **Verify:** `grep -rln stripe core/crates` matches the decision.
- **Size:** L

### P19.S02 — Visual dashboards
- **Features:** OPT-003, OPT-004
- **Depends on:** P12.S06, P17.S08
- **Do:** Decide under [O-3](../decisions.md#open-decisions). If yes, add one charts page first, and only move on to a canvas if people actually ask for it.
- **Acceptance:** Page loads under 1 second on 100 resources.
- **Verify:** `cd admin && bunx playwright test charts`
- **Size:** L

### P19.S03 — GitHub runners
- **Features:** OPT-005
- **Depends on:** P11.S02, P10.S02
- **Refs:** `ref/coolify/app/Jobs/ProvisionGithubRunnerJob.php`, `ref/coolify/app/Jobs/ReconcileGithubRunnersJob.php`, `ref/coolify/app/Services/GithubRunner`
- **Do:** Build only on a yes under [O-4](../decisions.md#open-decisions). Run Actions runners as managed containers with reconcile and cleanup. Treat them as untrusted: isolate each with Sysbox or a separate server.
- **Acceptance:** A workflow runs on a provisioned runner and the runner cleans up.
- **Verify:** Manual run against a real repo.
- **Size:** L

### P19.S04 — Translations
- **Features:** OPT-006
- **Depends on:** P17.S10
- **Do:** After the UI settles, extract strings and add a language setting. Community translations only.
- **Acceptance:** Switching language changes the UI with no missing keys.
- **Verify:** `cd admin && bun run test i18n`
- **Size:** M

### P19.S07 — Parking lot
- **Features:** OPT-016
- **Depends on:** P18.S07
- **Do:** Hold until after 1.0, then decide. Delete this row if nobody asks for it within a year.
- **Acceptance:** The row has a recorded yes or no after 1.0.
- **Verify:** Review this table after the 1.0 release.
- **Size:** S
