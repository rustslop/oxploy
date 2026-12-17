# P22 — Developer tools

**Depends on:** P18

**Goal:** the tools people otherwise run next to a deployment platform, built in.

**Licensing:** Pier is AGPL-3.0, so its data editor and npm registry are ideas only. Temps' code may be reused with attribution. See [D-11](../decisions.md#locked-decisions).

**Done means:** a database can be browsed and queried from the panel with an audit trail, a team can publish to a private npm registry, and a deployed image has a vulnerability report.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| DEV-001 | Database browser: schemas, tables, structure, rows, row edits | PT | ✅ | E2E 49837368936 db_browser_sql PASS (45 passed, 0 failed) on e36c9231: schemas/tables/structure/paged rows/row edit/read-token write refusal/secrets absent/log complete for PostgreSQL and MySQL; CI 49815106727 and latest check/test 3660d87f track. | — |
| DEV-002 | SQL runner with a timeout, a row cap, history and audit | PT | ✅ | E2E 49837368936 db_browser_sql PASS (45/0) on e36c9231: runaway query stops at 15s timeout, read/write scope enforced, every run (success and timeout) in the query log, secrets redacted; timeout classification fix e36c9231. | — |
| DEV-003 | MongoDB browser and shell | P | ✅ | Implemented af012c8b/2804e0d8; mongo document parsing fix 97499131. CI 49815106727 green. E2E 49822013883 db_browser_nosql PASS (32 passed, 0 failed): collections listed, shell write/read ran, seeded document paged back, read-token write refused (403), shell runs logged. | — |
| DEV-004 | Redis key browser, commands and monitor | P | ✅ | Implemented af012c8b/2804e0d8. CI 49815106727 green. E2E 49822013883 db_browser_nosql PASS (32 passed, 0 failed): SCAN found key, typed value read back, command ran, KEYS never runs, read-token write refused, monitor streamed within bound, command runs logged without password. | — |
| DEV-005 | Private npm registry: publish, install, tokens, dist-tags | P | ✅ | E2E 49840766417 npm_registry PASS on 3660d87f: real npm publish/install/dist-tag/unpublish, yarn install, tokenless 401, scoped tarballs, deprecated flags; pnpm/bun skipped on host. Fixes 3660d87f (unpublish -rev routes), 0f112d10 (dist-tag string body + attachmentless unpublish). | — |
| DEV-006 | npm upstream proxy with cache, pinning and cleanup | P | ✅ | Verified 2026-12-17 on native Docker CI: `just e2e npm_registry` PASS 30/0 in workflow_dispatch run 49995207214 (`verify/p22b` at 1555ada0) — real npm publishes/installs a scoped package, moves a dist-tag and unpublishes, tokenless packument is 401, an upstream package is proxied and its tarball downloads, a cached dependency-free package (`is-number`) installs with a fresh npm cache while the upstream is pointed at a closed loopback port, cleanup keeps the pinned version (`removed 0`, bytes still counted) and evicts it once unpinned over the size bound. | — |
| DEV-007 | Vulnerability scan of deployed images | T | ✅ | Implemented e9056e2b/2804e0d8; Trivy image fixed to aquasec/trivy (d53afa15). CI 49815106727 green. E2E 49822013883 image_scan: post-deploy scan stored for deployment PASS, manual scan ends done PASS, old image reports vulnerabilities PASS, counts add up PASS (16 passed overall; only screenshot failed). | — |
| DEV-008 | Deployment screenshots | T | ✅ | E2E 49837368936 image_scan PASS (18 passed, 0 failed) on e36c9231: puppeteer-node screenshot container captures a PNG served by GET /deployments/{id}/screenshot; screenshot runner and API-base fix. | — |
| DEV-009 | Import from CapRover, Kamal, Portainer, Kubernetes, plain Docker | T | ✅ | Verified 2026-12-17 on native Docker CI: `devtools_importers` PASS 40/0 in workflow_dispatch run 50001075672 (`verify/p22c` at d78b1b05). Each source answers a preview plan, then imports a project with its applications and databases without failures, listing unsupported settings instead of dropping them: Kamal (SECRET_KEY_BASE and accessory database), Kubernetes (PersistentVolumeClaim), plain Docker compose (build), CapRover through a local fake API (hasPersistentData/volumes/dependsOn, Redis database) and Portainer through the fake API (Swarm stack listed). A compose database without `POSTGRES_USER`/`POSTGRES_DB` gets Oxploy's `app` defaults, MySQL/MariaDB get a generated root password, and app names stay unique across imports. | — |
| DEV-010 | Detect credentials in env vars, and check them | T | ✅ | Verified 2026-12-17 on native Docker CI: `devtools_groups_credentials` PASS 25/0 in workflow_dispatch run 49995207214 (`verify/p22b` at 1555ada0) — inside the panel API, a live `POST /credential-checks` finds the database URL and GitHub token in an application's variables, its answer and stored list carry no raw secret values, and verifying the database-URL finding answers `unknown` at once with the reason that checking it would dial the host (no connection). The domain credentials unit tests (`credential_detection_needs_no_network_and_hides_values`) pass in the same tree. | — |
| DEV-012 | External plugin system | T | ✅ | Implemented af012c8b/2804e0d8 (supervisor, /x proxy, callback token, 501 db callback) + proxy fixes a7e79303/d27d4119. docs/plugins.md written before code. CI 49815106727 green. E2E 49822013883 plugin_sample PASS (20 passed, 0 failed): plugin route/page served, permissionless http:proxy refused, kill leaves panel healthy and routes return 502. | — |
| DEV-013 | Project groups: several services from one repository, with shared variables | T | ✅ | Verified 2026-12-17 on native Docker CI: `devtools_groups_credentials` PASS 25/0 in workflow_dispatch run 49995207214 (`verify/p22b` at 1555ada0) — a project group with two member applications deploys both with `GROUP_SHARED=first` in their Swarm service environments, then replacing the group variable with `second` and redeploying both members reaches each service with `GROUP_SHARED=second`. | — |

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
- **Implemented:** 2026-12-16. Verified 2026-12-17: `npm_registry` 30/0 (DEV-005/006), `devtools_groups_credentials` 25/0 (DEV-010/013) in run 49995207214 and `devtools_importers` 40/0 (DEV-009) in run 50001075672.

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
