# P19 — Optional, decision-gated work

**Depends on:** P00, P01, P02, P03, P04, P05, P09, P11, P12, P14, P16, P17, P18

**Goal:** a place for things that upstream has, or that other Rust projects do well, but that should not block 1.0.

**Rule:** nothing here starts without a yes on the matching [open decision](../decisions.md#open-decisions). Upstream features here still count on the scoreboard as ❌, so the numbers stay honest.

## Feature status

### In Dokploy or Coolify

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| OPT-001 | Stripe billing | DC | ❌ | Stubs: `core/crates/oxploy-api/src/routers/billing.rs:149`. Only useful for a hosted service | P19.S01 |
| OPT-002 | License keys | D | ❌ | Stub: `core/crates/oxploy-api/src/routers/license.rs:194`. Pointless unless features are sold | P19.S01 |
| OPT-003 | Canvas views of projects and servers | C | ❌ | Coolify `Dashboard/Canvas`, `ProjectCanvas`. Conflicts with the simple frontend | P19.S02 |
| OPT-004 | Traffic and fleet charts | C | ❌ | Coolify `Dashboard/TrafficAnalytics`. Data arrives in P12 | P19.S02 |
| OPT-005 | GitHub Actions runners | C | ❌ | Coolify `ProvisionGithubRunnerJob`, `GithubRunnerConfig` | P19.S03 |
| OPT-006 | Translations | C | ❌ | Coolify `lang/`. English only until the UI settles | P19.S04 |
| OPT-007 | Cloud-only limits and subscription checks | DC | ❌ | Coolify `ServerLimitCheckJob`, `Subscription*` jobs; Dokploy `canCreateMoreServers` | P19.S01 |

### Ideas from Rust references, not in either upstream

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| OPT-010 | Database browser and SQL runner | O | ❌ | Pier `db-browser`. Idea only: AGPL | P19.S05 |
| OPT-011 | Git-based config sync (resources as TOML) | O | ❌ | Komodo Resource Sync. Idea only: GPL | P19.S06 |
| OPT-012 | Procedures and scripted actions | O | ❌ | Komodo Actions, Procedures. Idea only: GPL | P19.S06 |
| OPT-013 | Private npm registry | O | ❌ | Pier. Idea only: AGPL. Probably out of scope | P19.S07 |
| OPT-014 | WireGuard mesh between servers | O | ❌ | Pier `network/wireguard.rs`. Idea only: AGPL | P19.S07 |
| OPT-015 | Error tracking, analytics, sandboxes | O | ❌ | Temps. Permissive, but a different product | P19.S07 |
| OPT-016 | Kubernetes target | O | ❌ | Komodo roadmap lists it as undecided | P19.S07 |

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

### P19.S05 — Database browser
- **Features:** OPT-010
- **Depends on:** P14.S04, P07.S02
- **Do:** Read-only by default; writes need an explicit permission and appear in the audit log. Built from scratch, because Pier's code is AGPL.
- **Acceptance:** Browse a table and run a query. A read-only role cannot write.
- **Verify:** `just e2e db_browser`
- **Size:** L

### P19.S06 — Config as code and automation
- **Features:** OPT-011, OPT-012
- **Depends on:** P16.S01
- **Do:** Decide after 1.0 under [O-5](../decisions.md#open-decisions). Design from Komodo's public docs only, because its code is GPL.
- **Acceptance:** Sync applies a repo's TOML to resources with a preview step.
- **Verify:** `just e2e config_sync`
- **Size:** XL

### P19.S07 — Parking lot
- **Features:** OPT-013, OPT-014, OPT-015, OPT-016
- **Depends on:** P18.S07
- **Do:** Hold until after 1.0. Each needs a separate decision, and most are different products. Delete rows that nobody asks for within a year.
- **Acceptance:** Each row has a recorded yes or no after 1.0.
- **Verify:** Review this table after the 1.0 release.
- **Size:** S
