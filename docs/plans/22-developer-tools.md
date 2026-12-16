# P22 — Developer tools

**Depends on:** P18

**Goal:** the tools people otherwise run next to a deployment platform, built in.

**Licensing:** Pier is AGPL-3.0, so its data editor and npm registry are ideas only. Temps' code may be reused with attribution. See [D-11](../decisions.md#locked-decisions).

**Done means:** a database can be browsed and queried from the panel with an audit trail, a team can publish to a private npm registry, and a deployed image has a vulnerability report.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| DEV-001 | Database browser: schemas, tables, structure, rows, row edits | PT | 🟡 | Implemented af012c8b/e9056e2b/2804e0d8; structure-trim fix 97499131. CI 49815106727 (check,test, 5ef5d074) green. E2E 49822013883 (5ef5d074): db_browser_sql 43 passed / 2 failed — structure/rows/row-edit/read-token now PASS for postgres+mysql; only 'every run is in the log' still fails (timeout entry missing from log). Not ✅ until log assertion green. | P22.S01 |
| DEV-002 | SQL runner with a timeout, a row cap, history and audit | PT | 🟡 | Implemented af012c8b/2804e0d8. CI 49815106727 green. E2E 49822013883: runaway query refused and stopped near timeout PASS (postgres+mysql), but 'every run is in the log' FAIL (timeout entry not found in query-log response). Runner/timeout proven; audit-log completeness not fully proven. | P22.S01 |
| DEV-003 | MongoDB browser and shell | P | ✅ | Implemented af012c8b/2804e0d8; mongo document parsing fix 97499131. CI 49815106727 green. E2E 49822013883 db_browser_nosql PASS (32 passed, 0 failed): collections listed, shell write/read ran, seeded document paged back, read-token write refused (403), shell runs logged. | P22.S02 |
| DEV-004 | Redis key browser, commands and monitor | P | ✅ | Implemented af012c8b/2804e0d8. CI 49815106727 green. E2E 49822013883 db_browser_nosql PASS (32 passed, 0 failed): SCAN found key, typed value read back, command ran, KEYS never runs, read-token write refused, monitor streamed within bound, command runs logged without password. | P22.S02 |
| DEV-005 | Private npm registry: publish, install, tokens, dist-tags | P | 🟡 | Implemented af012c8b/2804e0d8 + fixes a7e79303/d27d4119/97499131 (scoped tarball/attachments) + 4353d863 (dist-tags listing, unpublish-via-PUT). CI 49826100687 check,test dispatched on 2c4a148d. E2E 49822013883 npm_registry 22 passed / 3 failed: publish/install/yarn install/unauthorized PASS; dist-tag move 404 + beta tag missing + unpublish version still present (fixes in 4353d863, not yet E2E-verified). | P22.S03 |
| DEV-006 | npm upstream proxy with cache, pinning and cleanup | P | 🟡 | Implemented 2804e0d8. CI 49815106727 green. E2E 49822013883: upstream package proxied PASS and proxied tarball downloads PASS; scenario as a whole still red due to DEV-005 dist-tag/unpublish gaps (not proxy gaps). | P22.S03 |
| DEV-007 | Vulnerability scan of deployed images | T | ✅ | Implemented e9056e2b/2804e0d8; Trivy image fixed to aquasec/trivy (d53afa15). CI 49815106727 green. E2E 49822013883 image_scan: post-deploy scan stored for deployment PASS, manual scan ends done PASS, old image reports vulnerabilities PASS, counts add up PASS (16 passed overall; only screenshot failed). | P22.S04 |
| DEV-008 | Deployment screenshots | T | 🟡 | Implemented e9056e2b/2804e0d8 + scenario URL d27d4119 + screenshot runner switched to puppeteer node script 2c4a148d. CI 49826100687 check,test dispatched. E2E 49822013883: screenshot ask accepted but screenshot ended failed / 529-byte non-PNG (runner/image execution in DinD still not proven). Not ✅. | P22.S04 |
| DEV-009 | Import from CapRover, Kamal, Portainer, Kubernetes, plain Docker | T | 🟡 | Implemented af012c8b (oxploy-import planners, unsupported settings listed) + 2804e0d8 (API/pasted sources wired). Unit evidence: importers_ tests pass (pre-merge local). CI 49815106727 green (check+test includes workspace tests). No live CapRover/Portainer/Kubernetes panel import E2E. | P22.S05 |
| DEV-010 | Detect credentials in env vars, and check them | T | 🟡 | Implemented af012c8b/2804e0d8 (offline detection, redacted preview, verify only on demand; DB URLs never dialed). Domain tests pass (9, pre-merge local); CI 49815106727 green. No live panel E2E. | P22.S04 |
| DEV-012 | External plugin system | T | ✅ | Implemented af012c8b/2804e0d8 (supervisor, /x proxy, callback token, 501 db callback) + proxy fixes a7e79303/d27d4119. docs/plugins.md written before code. CI 49815106727 green. E2E 49822013883 plugin_sample PASS (20 passed, 0 failed): plugin route/page served, permissionless http:proxy refused, kill leaves panel healthy and routes return 502. | P22.S06 |
| DEV-013 | Project groups: several services from one repository, with shared variables | T | 🟡 | Implemented e9056e2b/2804e0d8 (schema + CRUD/members/shared vars, deploy reads group vars). CI 49815106727 green. No deploy E2E proving a group var change reaches each member service on next deploy. | P22.S05 |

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
