# P22 — Developer tools

**Depends on:** P18

**Goal:** the tools people otherwise run next to a deployment platform, built in.

**Licensing:** Pier is AGPL-3.0, so its data editor and npm registry are ideas only. Temps' code may be reused with attribution. See [D-11](../decisions.md#locked-decisions).

**Done means:** a database can be browsed and queried from the panel with an audit trail, a team can publish to a private npm registry, and a deployed image has a vulnerability report.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| DEV-001 | Database browser: schemas, tables, structure, rows, row edits | PT | ❌ | `ref/pier/crates/pier-core/src/api/db_browser.rs`. Temps lists `database-browser` in `ref/temps/crates/temps-core/src/feature_maturity.rs` | P22.S01 |
| DEV-002 | SQL runner with a timeout, a row cap, history and audit | PT | ❌ | `ref/pier/crates/pier-core/src/api/db_browser.rs`, `ref/temps/crates/temps-providers/src/query_service.rs` | P22.S01 |
| DEV-003 | MongoDB browser and shell | P | ❌ | `ref/pier/crates/pier-core/src/api/db_nosql.rs` | P22.S02 |
| DEV-004 | Redis key browser, commands and monitor | P | ❌ | `ref/pier/crates/pier-core/src/api/db_nosql.rs` | P22.S02 |
| DEV-005 | Private npm registry: publish, install, tokens, dist-tags | P | ❌ | `ref/pier/crates/pier-core/src/api/npm.rs`, `ref/pier/crates/pier-core/src/registry/mod.rs` | P22.S03 |
| DEV-006 | npm upstream proxy with cache, pinning and cleanup | P | ❌ | `ref/pier/crates/pier-core/src/registry/upstream.rs` | P22.S03 |
| DEV-007 | Vulnerability scan of deployed images | T | ❌ | `ref/temps/crates/temps-vulnerability-scanner` | P22.S04 |
| DEV-008 | Deployment screenshots | T | ❌ | `ref/temps/crates/temps-screenshots/src/lib.rs` | P22.S04 |
| DEV-009 | Import from CapRover, Kamal, Portainer, Kubernetes, plain Docker | T | ❌ | `ref/temps/crates/temps-import`. Dokploy and Coolify are in P18.S06 | P22.S05 |
| DEV-010 | Detect credentials in env vars, and check them | T | ❌ | `ref/temps/crates/temps-credential-checks/src/lib.rs` | P22.S04 |
| DEV-012 | External plugin system | T | ❌ | `ref/temps/crates/temps-external-plugins`, `ref/temps/crates/temps-plugin-sdk` | P22.S06 |
| DEV-013 | Project groups: several services from one repository, with shared variables | T | ❌ | `ref/temps/crates/temps-project-groups` | P22.S05 |

## Steps

### P22.S01 — SQL data editor
- **Features:** DEV-001, DEV-002
- **Depends on:** P18.S07
- **Do:** Build from scratch, reaching databases over the Docker network, with no public port. Browse schemas, tables, structure and paged rows, for Postgres and the MySQL family. Run queries with a 15-second timeout and a 1,000-row cap. Reading needs viewer access. Writing needs editor access. Log every query with who ran it, status, row count and duration.
- **Acceptance:** A viewer can browse and cannot run a write. A runaway query stops at its timeout. Every run appears in the log. Secrets never appear in responses.
- **Verify:** `just e2e db_browser_sql`
- **Size:** L

### P22.S02 — MongoDB and Redis data editor
- **Features:** DEV-003, DEV-004
- **Depends on:** P22.S01
- **Do:** Add a collection and document browser with `mongosh` runs for MongoDB. Add a `SCAN`-based key browser with type-aware values, TTL, commands and a live monitor for Redis-family engines. Same access rules and logging as P22.S01.
- **Acceptance:** Browsing a large keyspace never runs `KEYS`. A viewer cannot run a write. Runs are logged.
- **Verify:** `just e2e db_browser_nosql`
- **Size:** M

### P22.S03 — npm registry
- **Features:** DEV-005, DEV-006
- **Depends on:** P18.S07
- **Do:** Serve an npm-compatible API from the binary, under a path. Support publish, install, login, dist-tags, deprecate, unpublish and scoped packages, with tokens. Proxy an upstream with `If-None-Match` revalidation, lazy tarball fetch, pinning and size-bounded cleanup. Written from the npm registry API docs, because Pier's code is AGPL.
- **Acceptance:** Real `npm`, `pnpm`, `yarn` and `bun` clients publish and install in E2E. A cached package installs while the upstream is down. A token without access gets `401`.
- **Verify:** `just e2e npm_registry`
- **Size:** XL

### P22.S04 — Scans, screenshots and credential checks
- **Features:** DEV-007, DEV-008, DEV-010
- **Depends on:** P18.S07
- **Do:** Run a scanner container (Trivy or Grype; record the choice) on an image after deploy, and store results per deployment. Optionally take a screenshot after a successful deploy, using a headless browser container. Detect likely credentials in env vars with no network calls, and verify them only when a user asks.
- **Acceptance:** An image with a known CVE is reported. A failed scan never fails a deploy. A screenshot appears on the deployment. Detection makes no network request.
- **Verify:** `just e2e image_scan`
- **Size:** L

### P22.S05 — More importers and project groups
- **Features:** DEV-009, DEV-013
- **Depends on:** P18.S06
- **Do:** Add a plan-then-execute importer for each source, reusing the importer design from P18.S06. Temps' importers may be reused with attribution. Add project groups, where several services come from one repository and share inherited variables.
- **Acceptance:** Each importer shows a plan and imports a fixture. Unsupported settings are listed rather than dropped. A group change to a shared variable reaches each service on its next deploy.
- **Verify:** `cargo test -p oxploy-import importers_`
- **Size:** L

### P22.S06 — Plugins
- **Features:** DEV-012
- **Depends on:** P16.S07
- **Do:** Add a plugin protocol: a plugin is a separate process that talks to the panel over a documented API, with a declared permission list, and can add routes under `/x/<plugin>`. Add an SDK. Plugins never run inside the panel process. Add a threat model before any code.
- **Acceptance:** A sample plugin adds a route and a page. It cannot exceed its declared permissions. Killing it leaves the panel healthy.
- **Verify:** `just e2e plugin_sample`
- **Size:** XL
