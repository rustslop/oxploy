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

### Adopt later (reference review, 2026-12-24)

These wait for an owner decision. Sizes are estimates for the single feature.

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| OPT-017 | MCP clients sign in with OAuth | D | ❌ | The MCP server takes API tokens only. Size L | P19.S08 |
| OPT-018 | Resource limit profiles per server | D | ❌ | Only per-service limits exist. Size L | P19.S08 |
| OPT-019 | S3 destinations without static keys | D | ❌ | Both keys are required (`core/crates/oxploy-api/src/routers/destination.rs:103`). The S3 client runs in the panel, so this needs an owner-only gate. Size M | P19.S08 |
| OPT-020 | Exclude repositories from a Git provider | D | ❌ | No exclusion list. Size M | P19.S08 |
| OPT-021 | Receive email through SES into project inboxes | T | ❌ | Sending only; needs SVC-007 first. Size XL | P19.S08 |
| OPT-022 | Vault credentials for agents and sandboxes without handing over the secret | T | ❌ | Secret managers resolve at deploy only. Size XL | P19.S08 |
| OPT-023 | Follow an image by semver or tag pattern | T | ❌ | The image check watches the configured tag only. Size M | P19.S08 |
| OPT-024 | Registry login health checks | T | ❌ | Logins exist (SRV-023) with no expiry or health check. Size S | P19.S08 |
| OPT-025 | Scale one service of a compose stack | P | ❌ | Only Swarm stacks can scale. Size XL | P19.S08 |
| OPT-026 | A changes-pending indicator for any saved edit | C | ❌ | Only shared variable and domain edits are flagged. Size M | P19.S08 |
| OPT-027 | Deliver credentials to applications as files | T | ❌ | Variables only; compose file secrets excepted. Size M | P19.S08 |
| OPT-028 | Pinned digests for database and helper images | T | ❌ | Plain tags. Size M | P19.S08 |
| OPT-029 | Refuse images that run as root | T | ❌ | No check. Size S | P19.S08 |
| OPT-030 | API key default expiry and allowed source networks | T | ❌ | Expiry is optional and the IP allow-list is instance-wide. Size S | P19.S08 |
| OPT-031 | Let an OAuth provider create users while sign-up is closed | C | ❌ | Social OAuth follows the global toggle. Size S | P19.S08 |
| OPT-032 | Retry-safe source upload | T | ❌ | Every upload queues a new deploy. Size S | P19.S08 |
| OPT-033 | Filter application logs by environment | T | ❌ | Stored logs have no environment column. Size S | P19.S08 |
| OPT-034 | Check a rollback image before starting | T | ❌ | A missing image fails the job late. Size S | P19.S08 |
| OPT-035 | Database import that keeps users and passwords | C | ❌ | Imports do not filter account statements. Size M | P19.S08 |
| OPT-036 | Free disk check for imports | C | ❌ | Only a size cap. Size S | P19.S08 |
| OPT-037 | Explain a broken Git connection | C | ❌ | The raw Git error is shown. Size S | P19.S08 |
| OPT-038 | Log level colours | CP | ❌ | Log lines are not coloured. Size S | P19.S08 |
| OPT-039 | Hide actions the role cannot use | D | ❌ | The admin does not read the permissions of the user. Size M | P19.S08 |
| OPT-040 | Default organization from the UI | D | ❌ | The API route has no admin caller. Size S | P19.S08 |
| OPT-041 | Last run in the backups overview | D | ❌ | The tab lists schedules only. Size S | P19.S08 |
| OPT-042 | Vulnerability database age | T | ❌ | Scans show no database date. Size S | P19.S08 |
| OPT-043 | List and switch off the calls the server makes by itself | T | ❌ | Only endpoint overrides. Size M | P19.S08 |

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

### P19.S08 — Features to adopt later
- **Features:** OPT-017, OPT-018, OPT-019, OPT-020, OPT-021, OPT-022, OPT-023, OPT-024, OPT-025, OPT-026, OPT-027, OPT-028, OPT-029, OPT-030, OPT-031, OPT-032, OPT-033, OPT-034, OPT-035, OPT-036, OPT-037, OPT-038, OPT-039, OPT-040, OPT-041, OPT-042, OPT-043
- **Depends on:** P18.S07
- **Do:** Wait for the owner to decide which of these to build. Give each approved one a row and a step in the plan that owns its area, and remove the declined ones with the decision recorded here.
- **Acceptance:** Every row has a recorded yes or no.
- **Verify:** Review this table with the owner.
- **Size:** XL
