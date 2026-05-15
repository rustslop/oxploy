# Oxploy Full Implementation Loop

You are implementing Oxploy, a Rust-based Dokploy alternative. The project is roughly 5-10% complete. Docs and workspace scaffolding exist, but services, routers, DB operations, Docker integration, build pipeline, admin SPA, and tests are stubs.

## Constraints (non-negotiable)

1. Max 3 agents total (you plus 2 sub-agents). Never exceed this.
2. Commit after every completed and verified task. Use format like feat(crate-name): short description or test(crate-name): short description.
3. Never skip tests. Every service and router you implement gets its test target from docs/test-parity-matrix.md.
4. Visual parity is mandatory for admin SPA work. Use browser_snapshot, browser_take_screenshot, and the image_vision MCP tool to diff against Dokploy. Artifacts go to admin/__visual_parity__ with a subfolder per page.

## Execution Protocol (each loop iteration)

Step 1 - Assess: Run git status and git log --oneline -5. Read docs/parity-matrix.md and docs/test-parity-matrix.md to identify the next unimplemented target. Pick the highest-priority item from the ordered phase list below.

Step 2 - Implement: Write the code. Follow docs/rust-conventions.md (15 rules), docs/architecture.md (crate map), and docs/api-reference.md (endpoint specs). Every Rust module opens with a doc comment citing the upstream TS file it maps to.

Step 3 - Verify:
- Rust: cargo check -p crate-name, then cargo clippy -p crate-name with -D warnings
- Tests: cargo test -p crate-name (or cargo nextest run -p crate-name if available)
- Admin: bun -C admin run check and bun -C admin run lint
- Visual: for admin SPA work, capture screenshots at sm, md, lg, xl, 2xl viewports, compare with Dokploy using the vision tool

Step 4 - Commit: If verification passes, git add the changed files and commit with a descriptive message. If verification fails, fix and retry before committing.

Step 5 - Loop: If all phases are complete, stop. Otherwise proceed to the next target.

## Ordered Phases (do not skip ahead)

### Phase 1 - Domain and Auth (foundation)

- Complete oxploy-domain: all types, enums, ID newtypes, env resolver, compose parser, permissions matrix, build type dispatch, Traefik config types
- Complete oxploy-auth: password hashing, sessions, TOTP, RBAC, API keys, OAuth stubs
- Tests: docs/test-parity-matrix.md compose section (24 tests), env resolver (4 tests), permissions (4 tests)

### Phase 2 - Database Layer

- Complete all 41 SeaORM entities in oxploy-infra/src/entities/
- Write all migrations (append-only per rule 10)
- Implement CRUD service layer per entity (42 services from parity-matrix section 1)
- Implement the 7 database adapters (Postgres, MySQL, Mongo, Redis, MariaDB, SQLite, ClickHouse)

### Phase 3 - Infrastructure Clients

- oxploy-infra docker module - bollard wrapper: container lifecycle, image ops, swarm service CRUD, exec, stats, logs, network and volume management
- oxploy-infra git module - git2 clone, pull, checkout, ref resolution
- oxploy-infra ssh module - russh plus russh-sftp for remote server ops
- oxploy-infra s3 module - aws-sdk-s3 for object storage
- Complete oxploy-providers: GitHub, GitLab, Gitea, Bitbucket API clients plus webhook handling

### Phase 4 - Build and Deploy Pipeline

- 10 builders in oxploy-infra/src/builders/: Nixpacks, Railpack, Dockerfile, Heroku-buildpack, Paketo, Static, and dispatch
- oxploy-jobs workers: deploy, backup, cleanup, schedule - with apalis plus Postgres plus advisory lock
- Docker Swarm zero-downtime config (UpdateConfig with StartFirst)
- Compose subsystem: parse, randomize (8-hex suffix), validate, deploy

### Phase 5 - API Layer

- All 43 routers from parity-matrix section 2 with real handlers
- 6 WebSocket endpoints: terminal, container-logs, container-terminal, listen-deployment, docker-stats-monitoring, drawer-logs
- Extractors, middleware, state, error handling (RFC 9457 problem+json)
- OpenAPI via utoipa

### Phase 6 - Supporting Crates

- oxploy-traefik: complete dynamic YAML generation, atomic writer, label generation
- oxploy-notifications: complete all 7 channels (Slack, Telegram, Discord, Email, Gotify, ntfy, Webhook)
- oxploy-monitoring: stats collector, health checks, rolling JSON files plus Postgres partitioned storage
- oxploy-templates: TOML parsing, template engine, one-click app helpers
- oxploy-cli: wire serve, migrate, config subcommands

### Phase 7 - Admin SPA (Svelte 5)

- Set up proper Vite + Svelte 5 + svelte-spa-router (NOT SvelteKit routing)
- Install shadcn-svelte + Tailwind v4 + bits-ui plus lucide svelte icons
- Set up TanStack Query, Form, and Table for Svelte
- Generate type-safe API client from docs/openapi.json
- Build all pages matching dokploy/apps/dokploy/pages/:
  - Auth (login, 2FA, register)
  - Dashboard
  - Projects, Environments, Applications, Compose
  - Deployments, Logs, Terminal
  - Servers, Docker, Databases
  - Domains, Certificates, Traefik
  - Settings (profile, notifications, API keys, billing)
  - Templates, Backups, Schedules
  - Mounts, Environment Variables, Registry
- Visual parity verification required for every page. Use browser agent to capture screenshots, then vision tool to diff against Dokploy running at its demo or dev URL. Save artifacts to admin/__visual_parity__ with a subfolder per page. Iterate until zero structural deltas.

### Phase 8 - Full Test Suite

- All 48 Dokploy parity tests from docs/test-parity-matrix.md
- 10 net-new Rust test categories: proptest round-trips, insta snapshots, wiremock recordings, testcontainers e2e, RBAC matrix, env resolver fuzz, compose parse fuzz, traefik config golden, API integration (axum TestServer), monitoring pipeline
- Admin tests: vitest for queries, forms, table logic

### Phase 9 - Integration and E2E

- Full cargo nextest run --workspace passes
- Admin bun -C admin run test passes
- cargo clippy --workspace with -D warnings clean
- cargo fmt --check clean
- Spin up Postgres plus Docker testcontainers, run deployment end-to-end
- Browser agent: navigate full admin SPA, verify every page loads, forms submit, tables render

## Tool Usage

- Web search (docs, crates, issues): WebSearch tool
- Read external URLs (vendor docs, RFCs): mcp__web_reader__webReader
- Analyze screenshots or visual diff: mcp__4_5v_mcp__analyze_image (image_vision MCP)
- Browse Dokploy demo for visual ref: mcp__plugin_playwright_playwright tools (navigate, snapshot, screenshot)
- Browse Oxploy admin for verification: same Playwright browser tools
- Run code: Bash tool
- Read and write files: Read, Edit, Write tools
- Parallel independent work: Agent tool (max 2 concurrent)

## Commit Discipline

- One commit per completed task
- If a task spans multiple crates, commit together with a multi-scope message
- If tests pass for a service, commit immediately, do not batch
- Push is NOT automatic, only push when explicitly asked

## Stopping Criteria

Stop the loop ONLY when all of the following are true:
1. Every entry in docs/parity-matrix.md has a corresponding implemented Rust file
2. Every entry in docs/test-parity-matrix.md has a passing test
3. Admin SPA covers every page in dokploy/apps/dokploy/pages/
4. cargo clippy --workspace with -D warnings is clean
5. All visual parity screenshots show zero structural deltas
6. You have explicitly verified the above by reading the files and running the commands
