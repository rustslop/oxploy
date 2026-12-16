# P22 — Developer tools

**Depends on:** P18

**Goal:** the tools people otherwise run next to a deployment platform, built in.

**Licensing:** Pier is AGPL-3.0, so its data editor and npm registry are ideas only. Temps' code may be reused with attribution. See [D-11](../decisions.md#locked-decisions).

**Done means:** a database can be browsed and queried from the panel with an audit trail, a team can publish to a private npm registry, and a deployed image has a vulnerability report.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| DEV-001 | Database browser: schemas, tables, structure, rows, row edits | PT | 🟡 | Implemented af012c8b/e9056e2b/2804e0d8 (browser routes over container network, 15s timeout, 1,000-row cap, viewer-read/editor-write, redacted audit) + psql -q fix a7e79303. CI green on merged tip (49752481398 check,test,admin). E2E db_browser_sql (49762691061) 41 passed / 4 failed (postgres+mysql structure columns empty; 'every run is in the log' failing); rerun 49766011150 in progress. Not ✅. | P22.S01 |
| DEV-002 | SQL runner with a timeout, a row cap, history and audit | PT | 🟡 | Implemented af012c8b/2804e0d8 (runner + history in db_query_log) + psql -q a7e79303. CI green (49752481398). E2E db_browser_sql (49762691061) log assertions still failing (see DEV-001); rerun 49766011150 in progress. Not ✅. | P22.S01 |
| DEV-003 | MongoDB browser and shell | P | 🟡 | Implemented af012c8b/2804e0d8 (mongosh browser/shell, same access/logging). CI green (49752481398). E2E db_browser_nosql (49762691061) 10 passed / 2 failed ('mongo browser', 'redis browser'); rerun 49766011150 in progress. Not ✅. | P22.S02 |
| DEV-004 | Redis key browser, commands and monitor | P | 🟡 | Implemented af012c8b/2804e0d8 (SCAN browser, typed values/TTL, command runner, bounded MONITOR). CI green (49752481398). E2E db_browser_nosql (49762691061) see DEV-003; rerun 49766011150 in progress. Not ✅. | P22.S02 |
| DEV-005 | Private npm registry: publish, install, tokens, dist-tags | P | 🟡 | Implemented af012c8b/2804e0d8 + scoped-name split fix a7e79303 + npmrc scenario fix d27d4119. CI green (49752481398). E2E npm_registry (49762691061) 18 passed / 7 failed: route/auth fixed (unauthorized now 401, upstream proxy PASS) but real npm publish still ENEEDAUTH (client-side auth config); rerun 49766011150 in progress. Not ✅. | P22.S03 |
| DEV-006 | npm upstream proxy with cache, pinning and cleanup | P | 🟡 | Implemented 2804e0d8 (upstream proxy + cache/pin/cleanup). CI green (49752481398). E2E npm_registry (49762691061) upstream proxy/tarball download checks PASS; scenario overall still fails on publish auth (see DEV-005). Rerun 49766011150 in progress. Not ✅. | P22.S03 |
| DEV-007 | Vulnerability scan of deployed images | T | 🟡 | Implemented e9056e2b/2804e0d8 (Trivy container, best-effort post-deploy, report per deployment) + image-name typo fix a7e79303. CI green (49752481398). E2E image_scan (49762691061) 14 passed / 2 failed: post-deploy scan row now stored (PASS) but manual scan failed (DinD could not pull aquasecurity/trivy: 404). Rerun 49766011150 in progress. Not ✅. | P22.S04 |
| DEV-008 | Deployment screenshots | T | 🟡 | Implemented e9056e2b/2804e0d8 (headless-browser container, PNG stored) + scenario explicit URL d27d4119. CI green (49752481398). E2E image_scan (49762691061) screenshot ask failed before URL fix (400 no domain); rerun 49766011150 in progress. Not ✅. | P22.S04 |
| DEV-009 | Import from CapRover, Kamal, Portainer, Kubernetes, plain Docker | T | 🟡 | Implemented af012c8b (oxploy-import planners, unsupported settings listed) + 2804e0d8 (API/pasted sources wired). Local unit evidence: cargo test -p oxploy-import importers_ 6/6 pass (pre-merge). CI green (49752481398). No live import E2E. Not ✅. | P22.S05 |
| DEV-010 | Detect credentials in env vars, and check them | T | 🟡 | Implemented af012c8b/2804e0d8 (offline detection, redacted preview, verify only on demand; DB URLs never dialed). Local domain tests pass (9). CI green (49752481398). No live panel E2E. Not ✅. | P22.S04 |
| DEV-012 | External plugin system | T | 🟡 | Implemented af012c8b/2804e0d8 (supervisor, /x proxy, callback token, 501 db callback) + proxy route root-match fix a7e79303 + stopped-plugin 502 d27d4119. docs/plugins.md written before code. CI green (49752481398). E2E plugin_sample (49762691061) 19 passed / 1 failed before 502 fix; rerun 49766011150 in progress. Not ✅. | P22.S06 |
| DEV-013 | Project groups: several services from one repository, with shared variables | T | 🟡 | Implemented e9056e2b/2804e0d8 (schema + CRUD/members/shared vars, deploy reads group vars). CI green (49752481398). No deploy E2E proving group var reaches each service. Not ✅. | P22.S05 |

## Steps

### P22.S01 — SQL data editor
- **Features:** DEV-001, DEV-002
- **Depends on:** P18.S07
- **Do:** Build from scratch, reaching databases over the Docker network, with no public port. Browse schemas, tables, structure and paged rows, for Postgres and the MySQL family. Run queries with a 15-second timeout and a 1,000-row cap. Reading needs viewer access. Writing needs editor access. Log every query with who ran it, status, row count and duration.
- **Acceptance:** A viewer can browse and cannot run a write. A runaway query stops at its timeout. Every run appears in the log. Secrets never appear in responses.
- **Verify:** `just e2e db_browser_sql`
- **Size:** L
- **Implemented:** 2026-12-16. Verification is deferred to the final pass (D-21).

### P22.S02 — MongoDB and Redis data editor
- **Features:** DEV-003, DEV-004
- **Depends on:** P22.S01
- **Do:** Add a collection and document browser with `mongosh` runs for MongoDB. Add a `SCAN`-based key browser with type-aware values, TTL, commands and a live monitor for Redis-family engines. Same access rules and logging as P22.S01.
- **Acceptance:** Browsing a large keyspace never runs `KEYS`. A viewer cannot run a write. Runs are logged.
- **Verify:** `just e2e db_browser_nosql`
- **Size:** M
- **Implemented:** 2026-12-16. Verification is deferred to the final pass (D-21).

### P22.S03 — npm registry
- **Features:** DEV-005, DEV-006
- **Depends on:** P18.S07
- **Do:** Serve an npm-compatible API from the binary, under a path. Support publish, install, login, dist-tags, deprecate, unpublish and scoped packages, with tokens. Proxy an upstream with `If-None-Match` revalidation, lazy tarball fetch, pinning and size-bounded cleanup. Written from the npm registry API docs, because Pier's code is AGPL.
- **Acceptance:** Real `npm`, `pnpm`, `yarn` and `bun` clients publish and install in E2E. A cached package installs while the upstream is down. A token without access gets `401`.
- **Verify:** `just e2e npm_registry`
- **Size:** XL
- **Implemented:** 2026-12-16. Verification is deferred to the final pass (D-21).

### P22.S04 — Scans, screenshots and credential checks
- **Features:** DEV-007, DEV-008, DEV-010
- **Depends on:** P18.S07
- **Do:** Run a scanner container (Trivy or Grype; record the choice) on an image after deploy, and store results per deployment. Optionally take a screenshot after a successful deploy, using a headless browser container. Detect likely credentials in env vars with no network calls, and verify them only when a user asks.
- **Acceptance:** An image with a known CVE is reported. A failed scan never fails a deploy. A screenshot appears on the deployment. Detection makes no network request.
- **Verify:** `just e2e image_scan`
- **Size:** L
- **Implemented:** 2026-12-16. Verification is deferred to the final pass (D-21).

### P22.S05 — More importers and project groups
- **Features:** DEV-009, DEV-013
- **Depends on:** P18.S06
- **Do:** Add a plan-then-execute importer for each source, reusing the importer design from P18.S06. Temps' importers may be reused with attribution. Add project groups, where several services come from one repository and share inherited variables.
- **Acceptance:** Each importer shows a plan and imports a fixture. Unsupported settings are listed rather than dropped. A group change to a shared variable reaches each service on its next deploy.
- **Verify:** `cargo test -p oxploy-import importers_`
- **Size:** L
- **Implemented:** 2026-12-16. Verification is deferred to the final pass (D-21).

### P22.S06 — Plugins
- **Features:** DEV-012
- **Depends on:** P16.S07
- **Do:** Add a plugin protocol: a plugin is a separate process that talks to the panel over a documented API, with a declared permission list, and can add routes under `/x/<plugin>`. Add an SDK. Plugins never run inside the panel process. Add a threat model before any code.
- **Acceptance:** A sample plugin adds a route and a page. It cannot exceed its declared permissions. Killing it leaves the panel healthy.
- **Verify:** `just e2e plugin_sample`
- **Size:** XL
- **Implemented:** 2026-12-16. Verification is deferred to the final pass (D-21).
