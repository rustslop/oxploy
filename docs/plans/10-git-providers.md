# P10 — Git providers and webhooks

**Depends on:** P00, P01

**Goal:** connect any supported Git host and deploy on push, with no manual token handling where the host offers an app.

**Done means:** against fake provider servers, each provider can connect, list repos and branches, and trigger a signed-webhook deploy.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| GIT-001 | Provider records: create, read, update, delete | DC | ✅ | `core/crates/oxploy-api/src/routers/git_provider.rs:45` | — |
| GIT-002 | List repositories | DC | ✅ | `GET /{github,gitlab,gitea,bitbucket}/repositories` | — |
| GIT-003 | List branches: GitLab, Gitea, Bitbucket | DC | ✅ | `core/crates/oxploy-providers/src/gitlab.rs:222` | — |
| GIT-004 | List GitHub branches | DC | ❌ | Client has it: `core/crates/oxploy-providers/src/github.rs:199`; no route | P10.S01 |
| GIT-005 | Test a provider connection | DC | ❌ | Upstream `testConnection` on all four; no route | P10.S01 |
| GIT-006 | Share a provider across an organization | D | ❌ | Upstream `gitProvider.toggleShare`; no route | P10.S01 |
| GIT-007 | Signed push webhooks | DC | ✅ | `core/crates/oxploy-api/src/routers/github.rs:16`; fails closed on unsigned requests | — |
| GIT-008 | Pull request webhooks | DC | ✅ | `core/crates/oxploy-api/src/routers/git_provider.rs:441` | — |
| GIT-009 | GitHub App installations and tokens | DC | ✅ | `core/crates/oxploy-api/src/routers/github.rs:350` | — |
| GIT-010 | GitHub App manifest flow: one-click create | DC | ❌ | Coolify `/source/github/redirect`; the user must create an app by hand | P10.S02 |
| GIT-011 | GitLab OAuth and token refresh | DC | 🟡 | `POST /gitlab/refresh-token`; refresh before expiry is unproven | P10.S03 |
| GIT-012 | Bitbucket API tokens | DC | 🟡 | App passwords are deprecated upstream; check the current auth method | P10.S03 |
| GIT-013 | Gitea tokens and refresh | DC | 🟡 | `POST /gitea/refresh-token`; refresh before expiry is unproven | P10.S03 |
| GIT-014 | Per-app manual webhook secret | C | 🟡 | `refresh_token` covers the deploy link; no per-provider secret | P10.S04 |
| GIT-015 | Detect public repos and default branches | C | ❌ | Coolify `RepositoryDetector` | P10.S04 |
| GIT-016 | Sync GitHub App permissions | C | ❌ | Coolify `GithubAppPermissionJob` | P10.S02 |
| GIT-017 | Deploy on Docker registry push | D | 🟡 | GHCR handled: `core/crates/oxploy-providers/tests/webhook_registry.rs`; no other registries | P10.S04 |
| GIT-018 | Registries: create, edit, delete, test | DC | ✅ | `core/crates/oxploy-api/src/routers/registry.rs`; passwords encrypted | — |
| GIT-019 | Webhook delivery history | Y | ❌ | `ref/ployer/crates/ployer-api/src/routes/webhooks.rs` | P10.S05 |
| GIT-020 | Read a repository to prefill settings | PT | ❌ | `ref/temps/crates/temps-git`, `ref/pier/crates/pier-core/src/api/sources.rs` | P10.S05 |
| GIT-021 | Deploy on a Soft Serve push | D | ❌ | Upstream reads `x-softserve-event` in `ref/dokploy/apps/dokploy/pages/api/deploy/[refreshToken].ts`. A draft is on `implementation` (P00.S07) that has never compiled | P10.S04 |

## Steps

### P10.S01 — Fill API gaps
- **Features:** GIT-004, GIT-005, GIT-006
- **Depends on:** P01.S01
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/github.ts`, `ref/dokploy/apps/dokploy/server/api/routers/git-provider.ts`
- **Do:** Add `GET /github/{id}/branches`. Add `POST /git-providers/{id}/test` for all four, returning the missing scope or the reason it failed. Add a share toggle with permission checks; shared credentials stay masked for everyone but the owner. `implementation` (P00.S07) has `list_github_branches`, the `test_*_connection` handlers, the provider share toggle and the provider list for permission assignment, with tests.
- **Acceptance:** Tests with fake servers cover success, expired token and missing scope. A member cannot read a shared provider's secret.
- **Verify:** `cargo test -p oxploy-api git_provider_`
- **Size:** S

### P10.S02 — GitHub App manifest flow
- **Features:** GIT-010, GIT-016
- **Depends on:** P10.S01
- **Refs:** `ref/coolify/app/Models/GithubApp.php`, `ref/coolify/app/Jobs/GithubAppPermissionJob.php`
- **Do:** Implement GitHub's public manifest flow: redirect to GitHub, then a callback exchanges the code for app id, private key and webhook secret. Store them encrypted, then lead the user to install the app. A periodic job syncs permissions and flags missing ones.
- **Acceptance:** Against a fake GitHub, the full flow stores working credentials, and a state mismatch is rejected.
- **Verify:** `cargo test -p oxploy-api github_manifest_`
- **Size:** M

### P10.S03 — Token lifecycle
- **Features:** GIT-011, GIT-012, GIT-013
- **Depends on:** P10.S01, P00.S07
- **Refs:** `ref/dokploy/packages/server/src/utils/providers/bitbucket.ts`, `ref/dokploy/packages/server/src/utils/providers/gitlab.ts`
- **Do:** Refresh tokens before use when they are close to expiry, and serialize refreshes per provider so a one-use refresh token is not burned by a race. Consider `token_refresh.rs` from P00.S07, together with the OAuth `authorize_url`, `exchange_code` and `refresh_access_token` methods and the token columns they need. Move Bitbucket to API tokens and keep app passwords working with a deprecation warning. Mark the provider broken and notify when refresh fails.
- **Acceptance:** 10 concurrent clones with an expired token perform exactly one refresh. A revoked token marks the provider broken.
- **Verify:** `cargo test -p oxploy-providers token_refresh_`
- **Size:** M

### P10.S04 — Webhook and detection extras
- **Features:** GIT-014, GIT-015, GIT-017, GIT-021
- **Depends on:** P10.S01
- **Refs:** `ref/coolify/app/Services/RepositoryDetector.php`, `ref/coolify/app/Http/Controllers/Webhook/Github.php`
- **Do:** Add per-provider manual webhook secrets for apps with no connected provider. Detect public repos and default branches through `git ls-remote` and provider APIs. Accept Docker Hub and generic registry webhooks with a token, with the Coolify-style `/deploy` API by tag or uuid handled in P16.S02. Accept Soft Serve pushes (`x-softserve-event`). `soft_serve.rs` on `implementation` (P00.S07) is a draft that has never compiled; make its 13 tests pass before trusting it.
- **Acceptance:** A signed manual webhook deploys, and a bad signature gets 401 with no deploy. A public URL returns its default branch. A Soft Serve push deploys.
- **Verify:** `cargo test -p oxploy-api webhook_manual_`
- **Size:** S

### P10.S05 — Deliveries and repository inspection
- **Features:** GIT-019, GIT-020
- **Depends on:** P10.S01
- **Do:** Record each webhook with its status, commit and outcome, with a retention limit. Add routes that read a file from a repository, so the UI can detect a compose file, `.env.example` or Dockerfile.
- **Acceptance:** A signed and an unsigned delivery both appear with the right status. Reading a file from a fake provider returns it, and a missing file returns `404`.
- **Verify:** `cargo test -p oxploy-api webhook_deliveries`
- **Size:** S
