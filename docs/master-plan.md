# Oxploy Master Plan

> **Single source of truth for remaining work.** Generated 2026-09-06 by the doc-compaction loop
> (4 parallel digest agents → synthesis → verification) over: `audit.md`, `audit-plans/*`,
> `CLAUDE.md`, `complete-feature-reference.md`, `parity-matrix.md`, `test-parity-matrix.md`,
> `dokploy-test-inventory.md`, `dokploy-api-extract.md`, `dokploy-schema-extract.md`,
> dokploy-repo `features.md` / `implementation-phases.md` / `installation.md`,
> `rust-conventions.md`, `stack-decisions.md`, `architecture.md`, `api-reference.md`,
> `ui-parity.md`, `runtime-hermes.md`.
>
> **Re-run the loop** (§9) whenever docs drift or after major upstream syncs. Do not start new
> planning docs — extend this one.

---

## 1. Ground Truth (verified current state)

- **Backend:** 14-crate Rust workspace in `core/` (docs saying 11 are stale). All 8 audit
  tiers complete: 81/81 items resolved, most with commit hashes, in `audit.md` Plan §.
  ~2,480 Rust tests passing, zero clippy warnings, ~96% `#[instrument]` coverage.
- **Working end-to-end:** app+compose deploy (local & SSH-remote Docker), 6 DB engines full
  lifecycle API surface, manual backup/restore (DB, compose volumes, web-server) to/from S3,
  cron scheduler for shell-command schedules, startup crash recovery, all 6 WebSocket
  endpoints, webhook push-to-deploy for all 4 git providers ( receivers are
  auth-gated — see plans/notifications-git.md), RBAC on 200+ handlers, DB-backed sessions,
  AES-256-GCM secrets at rest, template marketplace API.
- **Corrections from coverage-audit round 1** (supersede earlier optimistic claims):
  notification event dispatch is wired **only** for server-threshold alerts — the 12
  channels + 8 event flags exist but deploy/backup/cleanup jobs never send
  (plans/notifications-git.md #1); backup-config creation is broken (`destination_id` set
  to `service_id`) and scheduled DB/volume backups never fire
  (plans/databases-backups.md #2/#3); DB deploys bind no data volume, so database data is
  ephemeral across redeploys (plans/databases-backups.md #1); compose deploy is
  raw-YAML-only and app Swarm services ignore mounts/ports/networks
  (plans/compose-templates.md, plans/apps-builds.md #1).
- **Corrections from round 2 (wiring + schema audits)** — several "working" chains are
  broken in code: Traefik routes to `{app_name}` but services are `oxploy-{app_name}`
  (deployed apps unroutable); stop/start/reload silently no-op on the same mismatch;
  private-repo clones always fail (git credentials never resolved); compose & web-server
  manual backups always fail (enum stringification bug); DB restore always fails for
  oxploy-deployed engines (container label mismatch) and compose volume restore passes
  ciphertext S3 creds; the per-server advisory lock is a no-op (outside any transaction);
  no deploy log file is ever written (dirs never created) so WS deploy logs are empty;
  `deploy_with_logs` never deploys; Nixpacks can't run (binary absent from the image);
  schema is missing migrations 0166–0190 (6 tables, 12 column groups). Authoritative list:
  **plans/wiring-fixes.md** (21 links), **plans/schema-parity.md** (18), **plans/cli-install.md**.
- **Admin:** ~30-page Svelte 5 SPA, real API bindings, 8 e2e spec files exist (coverage
  incomplete), some pages have pre-existing type errors.
- **Reference:** `/Users/hmziq/os/deploy/dokploy`, branch `canary`, pinned at
  `d91e2029343738ac91a8416dbb60c9ce2494c391` (describe `v0.30.3-143-gd91e20293`, committed
  2026-09-06 20:26 +0500) — upstream `Dokploy/dokploy` tip
  `d7884c7ce94db3c35865d5ee6bf06b1f4b39d4c3` (+1,989 upstream commits per `git rev-list --count`
  at sync time 2026-09-06; newest tag reachable from HEAD is v0.30.3) with 6 research-doc commits
  on top. The pin is published as branch **`reference`** on the fork `hmziqrs/dokploy`; replicate
  the exact rev elsewhere with:
  `git clone -b reference git@github.com:hmziqrs/dokploy.git dokploy && git -C dokploy checkout d91e2029343738ac91a8416dbb60c9ce2494c391`.
  The `dokploy/` dir inside oxploy is an empty placeholder.
- **Audit fix-run 6 (2026-09-12) wire/behavior facts:** every error response carries
  `content-type: application/problem+json` with global rejection shaping (bad JSON/query
  bodies included); application + six DB-engine delete handlers return 404 on missing ids;
  5-field cron expressions are accepted (normalized to 6-field internally); certificate
  upload takes `private_key` and the billing response family is snake_case (camelCase
  outliers removed); application PATCH bumps `updated_at`; registry passwords are
  AES-256-GCM encrypted at rest; name sanitization is BE-enforced on create (the FE
  `cleanAppName` export was deleted — the helper survives module-internally for
  app_name derivation).

## 2. Rulings (settled — do not re-litigate)

These resolve contradictions the digest agents found across docs:

1. **`audit.md` authority order:** Summary Scorecard > tier checklist (all ✓) > §1–§26.
   Sections §1, §2, §3, §21, §22, §24, §26 and the "Capability Map by Crate" table are
   historical pre-Tier-4 snapshots — several of their claims are superseded. Do not treat
   them as current status. (They get archived per §8.)
2. **"Admin e2e missing" vs "8 e2e files":** files exist; the gap is *coverage*. Track as
   T-D1.
3. **Provider repo/branch pickers:** Tier 6 #60 marks them wired; §5/§25 say under-wired.
   Ruling: verify empirically once (T-A4), then update this plan and trust it.
4. **Paths:** code is standardized on `/etc/oxploy` (Tier 2 #15). Any doc still saying
   `/etc/dokploy` for oxploy runtime paths is wrong (CLAUDE.md Traefik section, CFR
   behavioral-parity pin, PHASES P6/P13/P15 — keep upstream-compat *behavior*, oxploy path
   root is `/etc/oxploy`).
5. **Monitoring storage:** free tier = rolling JSON files (288 pts @ 5 min). FEAT's
   "SQLite monitoring.db" refers to upstream's separate Go monitoring service — out of scope.
6. **Queue:** apalis + Postgres (no Redis, no Inngest). FEAT's BullMQ/Inngest mentions
   describe upstream architecture, not targets.
7. **Repo root** is `/Users/hmziq/os/deploy/oxploy` (docs citing `/Users/hmziq/ps/oxploy`
   are stale).
8. **Runtime:** this environment is ZCode. `runtime-hermes.md`'s tool catalog and
   `ui-parity.md`'s `image_vision` MCP reference describe other runtimes — remap parity
   verification to available browser + vision tooling; keep the workflow requirements
   (screenshots, viewports, delta report) unchanged.

## 3. Backlog — Tier A: Verification passes (do first; cheap, unblock the rest)

| # | Task | Why first | Source |
|---|------|-----------|--------|
| A1 | **Upstream delta audit**: diff old→new dokploy (+1,989 commits) for user-facing features; add new parity rows here | All parity targets predate the sync; new channels/builders/settings ops likely exist | S3 |
| A2 | Re-extract upstream API + schema from new checkout (routers, procedures, tables, enums counts) | Extracts dated pre-sync; counts (48 routers, ~350 procs, 61 tables) definitely drifted | S3 |
| A3 | Verify audit §20's "Missing" test rows (compose randomize/validation, env resolver, docker utils, build dispatch, traefik config, template processing) — audit.md has multiple stale "Missing" rows elsewhere (Ruling 1), so test before building | Feeds T-D | S1 |
| A4 | Verify provider picker wiring, RemoteExecutor coverage at all shell-exec call sites (audit gives conflicting counts: §26 says execAsyncRemote 44×, §19 says 30+), and tier1-plan "future" items (remote restore over SSH, schedule-triggered restore) | Three-way doc disagreement; multi-server correctness | S1, S3 |
| A5 | Check remaining unencrypted secret fields; enumerate and close or explicitly accept | Scorecard flags "some fields still unencrypted" | S1 |

## 4. Backlog — Tier B: Backend capability gaps

| # | Item | Notes | Source |
|---|------|-------|--------|
| B1 | Real Railpack, Heroku, Paketo builders | Currently clear-error stubs + `GET /settings/build-types` query API | audit #5 |
| B2 | Compose template subsystem (7 ops per audit; audit names 6 — resolve count during A2): deployTemplate, templates, getTags, processTemplate, previewTemplate, import | Requires template registry completion | audit #30 |
| B3 | Template remote registry sync | Engine done; sync missing | scorecard |
| B4 | Zip-upload (drop) build path | Backend route still missing entirely; the FE phantom upload call was removed in fix-run 6 (J-9) — the Source "Upload" tab now renders an explicit unavailability notice (docs/ui-divergence.md #29) | audit §4#8, §23.2 |
| B5 | Settings: 3 remaining ops — WebSocket settings endpoint, request-log integration, full utoipa OpenAPI generation | audit #35 |
| B6 | Pending-deployments queue listing endpoint | audit §1 |
| B7 | Job-runner concurrency-by-server parity with dokploy `apps/api` | Verify A4 first | audit arch note |
| B8 | OAuth token exchange (GitHub/GitLab/Gitea/Bitbucket) | Types only today | audit §11 |
| B9 | Notification webhook receiver/discovery (incoming) | scorecard |
| B10 | DB external credentials workflow + UI | scorecard |
| B11 | Docker inspect/filter variants + UI streaming leftovers | scorecard |
| B12 | Proxy path consistency sweep | scorecard |
| B13 | Monitoring: remaining settings ops; network chart binding | scorecard |
| B14 | Cluster-wide file upload (upstream `utils/cluster/upload.ts`) | Not covered by any tier | audit §19 |
| B15 | AI provider selector logic (router exists, no selection logic) | audit §19 |
| B16 | Certificate auto-renewal | audit §25 |
| B17 | Notification test-all endpoint | audit §25 |
| B18 | Cookie SameSite decision (Lax vs Strict) — decide and document | audit §22#7 |
| B19 | ✅ Resolved (fix-run 6): Destinations form collects/sends `access_key`/`secret_access_key` + bucket/region/organization_id (J-14); `isPreviewDeployment` no longer exists in admin | audit §23.4–5 |

## 5. Backlog — Tier C: Admin UI gaps (each requires the §7 visual-parity gate)

| # | Item | Source |
|---|------|--------|
| C1 | Application page: file-upload-to-container, deploy/build log streaming, `.env` import, volume management UI | audit §25 |
| C2 | Compose page: randomization toggle, service dependency graph, env-resolver UI, YAML editor with schema validation | audit §25 |
| C3 | Docker page: resource usage, image pull progress, volume browser, network inspect, prune dialog | audit §25 |
| C4 | Server setup automation UI + server resource monitoring UI (backend done — verify binding) | audit §25 |
| C5 | Template marketplace browser UI (after B2/B3) | scorecard |
| C6 | Fix pre-existing type errors in flagged pages; `bun -C admin run check` green | scorecard |

## 6. Backlog — Tier D: Test coverage

| # | Item | Notes |
|---|------|-------|
| D1 | Admin e2e coverage to parity (8 specs exist; extend to all pages/workflows) | audit Deep Audit row |
| D2 | Whatever A3 confirms missing from: compose randomize/validation, env resolver, docker utils, build dispatch, traefik config, template processing | audit §20 |
| D3 | Keep the standing bar: 48 upstream test files mapped case-for-case + 10 added categories (proptest round-trips, insta snapshots, wiremock, testcontainers e2e, RBAC matrix) | test-parity-matrix |

## 7. Backlog — Tier E: Docs & process housekeeping — ✅ DONE 2026-09-07

| # | Item | Status |
|---|------|--------|
| E1 | Rewrite stale CLAUDE.md (status, crate map, commands, paths) | ✅ Rewritten as the single agent guide |
| E2 | Fix stale reference-doc details (old paths, crate counts, MSRV, dep versions) | ✅ Moot — source docs archived; CLAUDE.md carries current values |
| E3 | Execute the retirement map (§8) | ✅ 14 docs moved to `docs/archive/` |
| E4 | Remap runtime tool references to the current runtime | ✅ CLAUDE.md written for the current runtime |

**Scope decisions needed from the user (block nothing else):** cloud/billing depth beyond the
existing `cfg(feature = "cloud")` stubs (Stripe vs LemonSqueezy); whether upstream's
Inngest-style orchestration and Drizzle-Studio-like DB UI are in scope; Soft Serve git
provider (present in test inventory, absent from feature reference).

## 8. Document map (consolidation executed 2026-09-07)

The repo has **three live documents**; everything else is retired:

| Live doc | Role |
|----------|------|
| `docs/master-plan.md` | **The one plan** — this file. All remaining work, rulings, constraints. Extend it; never create a new planning doc at the top level. |
| `CLAUDE.md` | The one agent guide — stack, rules, commands, invariants, UI-parity policy (durable content absorbed from the archived docs). |
| `README.md` | Project front page. |

**Sub-plans:** spawned on demand as `docs/plans/<slug>.md`, each linked from the master-plan
backlog row that spawned it. The row is updated (or the sub-plan archived) when the work lands.

**`docs/archive/`** — all 14 retired planning/audit docs (`audit.md`, `audit-plans/`,
`complete-feature-reference.md`, `parity-matrix.md`, `test-parity-matrix.md`,
`dokploy-test-inventory.md`, `dokploy-api-extract.md`, `dokploy-schema-extract.md`,
`rust-conventions.md`, `stack-decisions.md`, `architecture.md`, `api-reference.md`,
`ui-parity.md`, `runtime-hermes.md`). Dead by default; consult only for history or detail
that CLAUDE.md condenses. Where their content went:

- Status/progress/contradictions → §1–§2 here
- Remaining work → §3–§7 here
- Constraints/rules/policies → §10 here (condensed) + CLAUDE.md (full operating form)
- Upstream API/schema reference → superseded; Tier A2 regenerates fresh extracts from the
  updated checkout into `docs/plans/` when that task runs
- Implementation-phases roadmap → superseded by this backlog (phases 1–8 effectively done)
- Runtime/tooling specifics → CLAUDE.md reflects the current runtime

## 9. The compaction loop (how this plan was made & how to re-run it)

```
Phase 0  Partition   — shard docs into 4 groups (progress/targets/upstream/constraints)
Phase 1  Digest      — 4 parallel sub-agents, one per shard, fixed schema:
                       CURRENT STATE / REMAINING WORK / CONSTRAINTS /
                       CONTRADICTIONS / SUPERSEDE CANDIDATES
Phase 2  Synthesize  — merge digests → dedupe → tier → rewrite §1–§8 here
Phase 3  Verify      — 1 sub-agent fact-checks N sampled claims against sources
Phase 4  Repair      — fix flagged claims; bump the "Generated" date
```

Re-run triggers: upstream sync, an audit tier completion, or doc drift. On re-run, keep
§2 Rulings append-only (add new rulings, never delete) so decisions stay settled.

## 10. Non-negotiable constraints (condensed; full text in source docs)

- **Tier ordering:** verification → backend capability → UI → tests → docs. "A UI polish is
  wasted before the data it surfaces exists."
- **Oxploy-ahead list — never regress:** `ReverseProxy` trait (Traefik+Caddy), `oxploy setup`,
  argon2id auth, AES-256-GCM at rest, per-channel notification entities, ULID newtypes.
- **Parity lens:** capability end-to-end (route+service+job+infra+UI), not file/name matching;
  but file-level mapping completeness is also reviewed (parity-matrix verifiable counts).
- **15 rust-conventions rules** (unsafe deny, thiserror/anyhow split, RFC 9457, no
  unwrap/expect, enum dispatch, `&str`/`Cow`/`Bytes`, cancellation-safety docs,
  `#[instrument]`, SeaORM discipline, append-only migrations, CI gates, body limits,
  rate-limited auth, no hot-path dyn, ULID newtypes).
- **UI 1:1 hard rule:** visual parity gates on every admin change —
  `admin/__visual_parity__/{page}/` screenshots per viewport + delta report; "improvements"
  rejected; divergence only user-hostile-bug cases, logged in `docs/ui-divergence.md`.
- **API contract:** `{METHOD} /api/v1/{router}/{action}` mapping from tRPC; RFC 9457
  problem+json; six WS endpoints w/ 45 s ping; OpenAPI regenerates admin TS client — drift
  breaks the admin build by design.
- **Behavioral parity pins:** 3-day sessions w/ 24 h refresh, 8-hex compose suffix
  (`dokploy-network` never suffixed), traefik.me generation formula, Traefik naming
  conventions, no-retry deploy policy, ExecError shape.
- **Test bar:** case-for-case upstream port + 10 added categories; ≥85% coverage on
  domain/auth crates; a flake is a bug (quarantine via `#[ignore]` + issue, never rerun).
- **Cloud/enterprise:** stays behind `cfg(feature = "cloud")`.

## 11. Coverage audit-fix loop

Purpose: drive plan coverage to **100% of upstream Dokploy's user-facing feature surface**.
The loop runs in rounds; each round is a full sweep. A round terminates when its convergence
pass yields **zero net-new findings**. The overall audit is done when a clean round follows
the completion of all sub-plans.

### Round phases

1. **SWEEP** — N parallel area auditors (one per partition in §11.1). Each enumerates the
   user-facing capabilities in its upstream files, locates the oxploy equivalent
   (grep-verified, not assumed), classifies `PRESENT / PARTIAL / STUB / MISSING`, dedupes
   against master-plan backlog rows and existing sub-plans, and returns findings with
   upstream `path + symbol` evidence.
2. **PLAN** — net-new findings are written into sub-plans `docs/plans/<area>.md` (goal,
   upstream refs, current state, tasks with acceptance criteria, verification gate). The
   sub-plan index (§11.2) and any affected backlog rows are updated.
3. **CONVERGE** — a fresh verifier re-sweeps with the updated plans in hand; anything found
   that no plan covers is patched into a plan within the same round.
4. **LOG** — append a row to the round log (§11.3). Rerun triggers: upstream sync, a major
   sub-plan landing, or on demand.

### Rules

- Findings must cite upstream evidence (`file + symbol`); oxploy status claims must be
  grep-verified against `core/` / `admin/`.
- Items already in the backlog are never re-reported as new — reference the row ID.
- Upstream restructure note: routers in `apps/dokploy/server/api/routers/`, services in
  `packages/server/src/services/`, db schema in `packages/server/src/db/`, auth in
  `packages/server/src/auth/`, auxiliary apps in `apps/{api,schedules,monitoring}/`.

### 11.1 Area partitions

| # | Area | Upstream scope | Oxploy scope |
|---|------|----------------|--------------|
| 1 | Applications & builds | routers: application, deployment, preview-deployment, patch, rollbacks, mount, port, docker-image, docker-disk-usage; services: application, deployment, patch-repo, preview-deployment, builders (nixpacks/railpack/buildpacks/static/dockerfile) | oxploy-api app/deployment routers, oxploy-jobs build/deploy, oxploy-domain build_type |
| 2 | Compose & templates | routers: compose; services: compose, templates, one-click registry | oxploy-templates, domain compose, jobs compose deploy, marketplace |
| 3 | Databases & backups | routers: postgres, mysql, mariadb, mongo, redis, libsql, backup, destination, volume-backups; services: same + backup/restore utils | oxploy-infra db services, oxploy-jobs backup/restore |
| 4 | Servers, cluster, docker, settings, monitoring | routers: server, cluster, swarm, docker, docker-volume, network, settings, overview; services: server, cluster, docker, settings; apps/api, apps/schedules, apps/monitoring (Go) | oxploy-monitoring, infra docker/server, settings router, jobs scheduler/cleanup |
| 5 | Auth, org, access | routers: user, organization, admin, proprietary/* (audit-log, custom-role, forward-auth, license-key, scim, sso, whitelabeling); packages/server auth | oxploy-auth, auth/user/org/sso/license routers |
| 6 | Notifications & git providers | routers: notification, github, gitlab, gitea, bitbucket, git-provider; services: notification, provider services, cdn | oxploy-notifications, oxploy-providers, matching routers |
| 7 | Proxy, domains, certs & misc | routers: domain, security, redirects, certificate, registry, ssh-key, tag, ai, schedule, dns-provider, vault-provider, environment, project; services: domain, security, certificate, dns-provider, permission | oxploy-traefik/caddy/proxy, matching routers |
| 8 | Admin UI | apps/dokploy/pages/** + key components | admin/src routes/pages |

### 11.2 Sub-plan index

| Sub-plan | Area | Tasks | Net-new findings | Status |
|----------|------|-------|------------------|--------|
| [plans/apps-builds.md](plans/apps-builds.md) | Applications & builds | 13 (3×P0) | R1: 11 | Open |
| [plans/compose-templates.md](plans/compose-templates.md) | Compose & templates (absorbs B2/B3) | 11 (4×P0) | R1: 10 | Open |
| [plans/databases-backups.md](plans/databases-backups.md) | Databases & backups | 15 (3×P0) | R1: 17 | Open |
| [plans/servers-monitoring.md](plans/servers-monitoring.md) | Servers/cluster/docker/settings/monitoring | 14 (3×P0) | R1: 15 | Open |
| [plans/auth-org.md](plans/auth-org.md) | Auth, org & access | 13 (4×P0) | R1: 17 | Open |
| [plans/notifications-git.md](plans/notifications-git.md) | Notifications & git providers (extends B9/B17) | 10 (3×P0) | R1: 8 | Open |
| [plans/proxy-domains.md](plans/proxy-domains.md) | Proxy, domains, certs & misc (extends B15; new modules dns-provider/vault-provider) | 14 (2×P0) | R1: 19 | Open |
| [plans/admin-ui.md](plans/admin-ui.md) | Admin UI (extends C1–C6; round-2 addendum §tasks 13–19) | 19 | R1: ~14, R2: 35 | Open |
| [plans/wiring-fixes.md](plans/wiring-fixes.md) | **Broken happy paths — do first** (all P0) | 14 task groups / 21 links | R2: 21 | Open |
| [plans/schema-parity.md](plans/schema-parity.md) | Migrations: 6 missing tables + 12 column drifts | 5 batches | R2: 18 | Open |
| [plans/cli-install.md](plans/cli-install.md) | CLI, image, installer & config surface | 10 | R2: ~10 | Open |

Backlog rows absorbed into sub-plans: B2, B3, B9, B15, B17 (remain listed in §4–§5 as
pointers; the sub-plan task is authoritative). Tier A rows A3/A4 are prerequisites for
several sub-plan tasks (noted inline).

### 11.3 Round log

| Round | Date | Auditors | Net-new | Sub-plans written | Converged |
|-------|------|----------|---------|-------------------|-----------|
| 1 | 2026-09-07 | 8 parallel area auditors + 1 convergence verifier | ~101 | 8 | ✅ Yes — all findings mapped; missed-surface sweep (stripe/wss/queues/apps-api/emails/setup/router inventory) found nothing plannable outside cloud scope |
| 2 | 2026-09-07 | 4 blind-spot auditors (schema drift, wiring verification, CLI/install/config, UI component depth) + 1 convergence verifier | 84 (21 broken links, 18 schema gaps, 35 UI depth, 10 CLI/install) | 3 new (wiring-fixes, schema-parity, cli-install) + admin-ui addendum | ✅ Yes — pass found 1 gap (metrics-toggle UI); patched into admin-ui #17; blind spots now covered |

Round 2's lesson: Round 1 measured *feature presence*; Round 2 measured *presence vs. truth*
(wiring) and *data-layer foundation* (schema). Future rounds should re-run the wiring
verifier after each major sub-plan lands, and re-run all auditors on upstream sync.
