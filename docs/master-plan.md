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
  ~2,175 Rust tests passing, zero clippy warnings, ~96% `#[instrument]` coverage.
- **Working end-to-end:** app+compose deploy (local & SSH-remote Docker), 6 DB engines full
  lifecycle, backup/restore (DB, compose volumes, web-server) to/from S3, cron scheduler,
  startup crash recovery, all 6 WebSocket endpoints, all 12 notification channels + 8 events,
  webhooks for all 4 git providers, RBAC on 200+ handlers, DB-backed sessions, AES-256-GCM
  secrets at rest, template marketplace API.
- **Admin:** ~30-page Svelte 5 SPA, real API bindings, 8 e2e spec files exist (coverage
  incomplete), some pages have pre-existing type errors.
- **Reference:** `/Users/hmziq/os/deploy/dokploy` rebased onto upstream `canary`
  (+1,989 upstream commits per `git rev-list --count` at sync time 2026-09-06; newest tag
  reachable from HEAD is v0.30.3) with 6 research-doc commits on top. The `dokploy/` dir
  inside oxploy is an empty placeholder.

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
| B4 | Zip-upload (drop) build path | Missing entirely; UI button only console.logs | audit §4#8, §23.2 |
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
| B19 | Small admin bugs: Destinations form missing `access_key`/`secret_key` fields; `isPreviewDeployment` property bug | audit §23.4–5 |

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

## 7. Backlog — Tier E: Docs & process housekeeping

| # | Item |
|---|------|
| E1 | Rewrite CLAUDE.md stale sections: Implementation Status, Crate Map (14 crates), commands (they work), `/etc/dokploy` → `/etc/oxploy` |
| E2 | Fix stale reference-doc details: parity-matrix header ("not scaffolded"), old repo paths, crate counts, MSRV 1.85→1.88, stale dep versions (axum 0.8, bollard 0.20, apalis 0.7, thiserror 2) |
| E3 | Execute the retirement map in §8 (archive audit.md historical sections, move tier1 plan to completed/, delete DTI implementation guide) |
| E4 | Remap runtime-hermes.md / ui-parity.md tool references to the current runtime (per Ruling 8) |

**Scope decisions needed from the user (block nothing else):** cloud/billing depth beyond the
existing `cfg(feature = "cloud")` stubs (Stripe vs LemonSqueezy); whether upstream's
Inngest-style orchestration and Drizzle-Studio-like DB UI are in scope; Soft Serve git
provider (present in test inventory, absent from feature reference).

## 8. Doc retirement map

| Doc | Action |
|-----|--------|
| `audit.md` | Shrink to: Summary Scorecard + §3–§6 of this plan by reference + "Oxploy ahead" constraints. Archive §1–§3, §21–§24, §26 as `audit-archive/` (or delete — tier completion record in scorecard preserves the history) |
| `docs/audit-plans/tier1-restore-subsystem.md` | Move to `completed/`; its two "future integration" items are A4/Tier B candidates |
| `CLAUDE.md` | Keep as agent guide after E1 rewrite; this plan becomes its "Implementation Status" source |
| `dokploy-test-inventory.md` | Keep per-case checklists as task list; **delete** its "RUST PORT IMPLEMENTATION GUIDE" (prescribes wrong single-crate layout) and framework mapping (dup of test-parity-matrix §3) |
| `complete-feature-reference.md` | Keep as behavioral spec (exact defaults/commands/formats); dedupe §2.8/§4.16/§17.1 vs parity-matrix by cross-reference; fold its "Testing Patterns" away (dup) |
| `dokploy-api-extract.md` / `dokploy-schema-extract.md` | Keep as raw endpoint/schema contract until A2 re-extracts them from the new upstream |
| `parity-matrix.md` | Keep as the file→target mapping contract (add status column per §8 of S2 digest) |
| `stack-decisions.md`, `rust-conventions.md`, `ui-parity.md`, `api-reference.md` | Keep standalone — locked contracts/policy. Trim stale version literals (E2) |
| `architecture.md`, `runtime-hermes.md` | Absorb flows/process into this plan + CLAUDE.md; then archive |
| dokploy-repo `implementation-phases.md` | Historical roadmap — superseded by this plan's backlog (phases 1–8 are effectively done per ground truth; remaining items live in §4–§6) |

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
