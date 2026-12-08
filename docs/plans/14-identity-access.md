# P14 — Identity and access

**Depends on:** P00, P01, P13

**Goal:** teams, roles, tokens and sign-in methods from both projects, with no paid tiers or feature gates.

**Note on licensing:** many features here are in Dokploy's `/proprietary` directory. They are built from RFCs and our own design, never from that source. See [D-12](../decisions.md#locked-decisions).

**Done means:** an RBAC matrix test covers every route, and each sign-in method passes against a fake provider.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| IAM-001 | Register, login, logout | DC | ✅ | `core/crates/oxploy-api/src/routers/auth.rs`; live | — |
| IAM-002 | Password reset and email verification | DC | ✅ | `POST /auth/forgot-password`, `/auth/verify-email` | — |
| IAM-003 | TOTP 2FA and recovery codes | DC | ✅ | `POST /auth/2fa/*`; recovery codes are single-use | — |
| IAM-004 | Sessions: list, revoke, rolling refresh | D | ✅ | `DELETE /users/me/sessions/{id}`; WS re-checks every 30 seconds | — |
| IAM-005 | Organizations and teams | DC | ✅ | `core/crates/oxploy-api/src/routers/organization.rs` | — |
| IAM-006 | Invitations | DC | ✅ | `POST /organizations/{id}/invitations`; tokens hashed at rest | — |
| IAM-007 | Member roles and owner protection | DC | ✅ | `PATCH /organizations/{id}/members/{member_id}/role` | — |
| IAM-008 | Permission checks on routes | DC | 🟡 | Implemented on 2026-12-08: `extractors.rs` now loads the caller's active/default `member` row to resolve organization ID, role, granular `can_*` flags, and `resource_access` on both session and API key auth. Not yet verified: that is the final pass (D-21). | P14.S01 |
| IAM-009 | Resource-level member access | D | 🟡 | Implemented on 2026-12-08: `AuthUser` enforces organization isolation (404 on cross-org IDs) and project/environment/service/server scoping across project, environment, application, compose, server, and organization handlers; `update_member_permissions` accepts `accessed_projects`, `accessed_environments`, and `accessed_services`. Not yet verified: that is the final pass (D-21). | P14.S01 |
| IAM-010 | Custom roles | D | ✅ | `core/crates/oxploy-api/src/routers/custom_role.rs:243`; pending P00.S05 review | — |
| IAM-011 | API keys with expiry | DC | ✅ | `core/crates/oxploy-api/src/routers/api_key.rs:25`; hashed, constant-time check | — |
| IAM-012 | API token scopes | C | 🟡 | Implemented in the commit of P14.S04 on 2026-12-08: added `TokenScope`/`TokenScopes` (`read`, `read:sensitive`, `write`, `deploy`, `root`) in `oxploy-domain` and `oxploy-auth`, forward migration `m20261208_000014_add_api_token_scopes_and_ip_allowlist.rs` backfilling existing keys to `["root"]` with `legacy_root_warning = true`, permission intersection + HTTP method guard in `extractors.rs` (tokens never exceed owner rights; `read` gets 403 on writes; `deploy` can deploy and gets 403 on env reads), and secret masking without `read:sensitive` across env, database connection, Docker inspect, Traefik env, and cloud-init endpoints. Not yet verified: that is the final pass (D-21). | P14.S04 |
| IAM-013 | Token expiry warning | C | 🟡 | Implemented in the commit of P14.S04 on 2026-12-08: added `apikey.expiration_warning_sent_at`, hourly scheduled job `oxploy_jobs::token_expiry::check_api_token_expiry` (7-day warning window, 24-hour window for short-lived tokens <= 7 days, atomic at-most-once claim emitting `NotificationEvent::ApiTokenExpiring`), `POST /api-keys/check-expiry`, and expired-key rejection in `extractors.rs`. Not yet verified: that is the final pass (D-21). | P14.S04 |
| IAM-014 | OAuth: GitHub and Google | DC | ✅ | `core/crates/oxploy-api/src/routers/auth.rs:863` | — |
| IAM-015 | OAuth: Azure, Authentik, Clerk, Zitadel, GitLab, Bitbucket, Discord, Infomaniak | C | 🟡 | Implemented in the commit of P14.S05 on 2026-12-08: added table-driven 10-provider registry (`oxploy-domain::oauth::OAUTH_PROVIDERS`), forward migration `m20261208_000015_create_oauth_provider_settings.rs` storing AES-256-GCM encrypted per-provider configs (`enc:...`) rotated by `oxploy migrate-secret`, admin/public OAuth settings endpoints (`/settings/oauth`, `/settings/oauth/{provider}`, `/auth/oauth/providers`), and strict provider-verified email linking in `routers/auth.rs` with issuer-scoped account identities. Not yet verified: that is the final pass (D-21). | P14.S05 |
| IAM-016 | Generic OIDC SSO | DC | ✅ | `core/crates/oxploy-api/src/routers/sso.rs:244`; secrets encrypted | — |
| IAM-017 | SAML SSO | D | 🟡 | Implemented in the commit of P14.S06 on 2026-12-08: after reviewing `samael` (native xmlsec1/libxml2 FFI), `saml` (alpha), and `saml-rs` 0.8.0 (`bergshamra` `aws-lc`), built SP-initiated SAML 2.0 in `oxploy-auth::saml`, `oxploy-domain::sso`, `oxploy-api::routers::sso` (`GET /sso/{provider_id}/metadata`, `GET /sso/{provider_id}/login`, `POST /sso/{provider_id}/acs`, encrypted SP keys rotated by `oxploy migrate-secret`), and forward migration `m20261208_000016_create_saml_state_tables.rs` for atomic single-use pending requests and durable replay protection. Not yet verified: that is the final pass (D-21). | P14.S06 |
| IAM-018 | Enforce SSO | D | ✅ | `core/crates/oxploy-api/src/routers/sso.rs:577` | — |
| IAM-019 | Trusted origins | D | ✅ | `core/crates/oxploy-api/src/routers/sso.rs:647` | — |
| IAM-020 | SCIM provisioning | D | 🟡 | Implemented in the commit of P14.S07 on 2026-12-08: `/api/v1/scim/v2` serves Users with the `userName eq` filter and `startIndex`/`count` pagination, `GET`/`POST`/`PUT` (replaces `active`)/`DELETE` on `/Users/{id}`, and Groups that are the organization's `admin` and `member` roles (list, get, create, PATCH `members`), all scoped to the provider's organization behind a hashed bearer token; deprovisioning bans the account, revokes its sessions, and per RFC 7644 §3.6 the resource then answers 404, is left out of queries and groups, and creating its `userName` again reactivates it as a plain member. Remaining limits, each answered 4xx honestly: no PATCH on Users, no `/ServiceProviderConfig` discovery, no filter beyond `userName eq`, RFC 9457 errors instead of SCIM detail objects. Not yet verified: that is the final pass (D-21). | P14.S07 |
| IAM-021 | Passkeys | DC | 🟡 | Implemented in the commit of P14.S08 on 2026-12-08: `webauthn-rs` 0.5 in `oxploy-auth::passkey` and `core/crates/oxploy-api/src/routers/passkey.rs` gives `POST /auth/passkey/register/start` and `/finish`, `POST /auth/passkey/login/start` and `/finish`, `GET /users/me/passkeys` and `PATCH`/`DELETE /users/me/passkeys/{id}`, with challenges kept single-use in `passkey_challenge` (claimed under a row lock) and the instance toggle `web_server_settings.is_passkey_enabled` behind `GET`/`PUT /settings/passkeys` and the public `GET /auth/passkey/status` (forward migration `m20261208_000017`). Sign-in is by email, enforces user verification and skips the TOTP challenge; removing the last passkey of an account that has neither a password nor a linked provider gets 409. Not yet verified: that is the final pass (D-21). | P14.S08 |
| IAM-022 | Account deletion | DC | 🟡 | Implemented in the commit of P14.S03 on 2026-12-08: added `GET /users/me/delete-account/check`, `POST /users/me/delete-account/request` (stores SHA-256 hash in `verification` and emails a 15-minute code), `DELETE /users/me`, and `POST /organizations/{id}/transfer-ownership` (`core/crates/oxploy-api/src/routers/user.rs`, `organization.rs`), blocking sole organization owners with 409 and purging sessions, API keys, credentials, 2FA, passkeys, and memberships in one transaction. Not yet verified: that is the final pass (D-21). | P14.S03 |
| IAM-023 | Ban a user and impersonate | D | ✅ | `core/crates/oxploy-api/src/routers/admin.rs:56` | — |
| IAM-024 | Audit log: write, list, export | DC | ✅ | `core/crates/oxploy-api/src/middleware/audit.rs:120`; `core/crates/oxploy-api/src/routers/audit_log.rs:78`. The middleware half was a dead layer until P14.S02 found and fixed it — see IAM-038 | — |
| IAM-025 | Turn off the cloud-only gates | O | ✅ | All 34 `cfg(feature = "cloud")` gates removed (P14.S02): SCIM, SSO forward-auth, license, whitelabel, the audit middleware and `oxploy-infra::gpu` compile in the default build. The one survivor is Stripe billing, renamed to an honestly-named `billing` feature (`#![cfg(feature = "billing")]` at `core/crates/oxploy-api/src/routers/billing.rs:13`, held for the P19.S01 decision under O-2); CI's feature job and its pinning test followed the rename. Proven red-first by `core/crates/oxploy-api/tests/no_cloud_gate_tests.rs` (5 tests, real Postgres): the default build answers 401/200 (never 404) on `/scim/v2/Users`, `/sso/forward-auth`, `/license`, `/whitelabel/logo` and `/whitelabel/public`, GPU status runs the real `nvidia-smi` probe (no more stub), the audit middleware records a mutation through `app()`, and billing 404s without the feature. The SCIM (7) and whitelabel (16) wire suites now run un-gated in the default build. The Verify grep prints exactly one line — a prose `//!` comment at `m20250907_000004_add_cloud_gated_tables.rs:10`, byte-frozen by the append-only ledger (D-16) and therefore uneditable; the pinned source-scan test enforces that this is the ONLY survivor by exact file/line/content. Round-2 honesty re-audit (2026-11-19): `cargo test -p oxploy-api --test no_cloud_gate_tests` re-ran green 5/5 on the shared real Postgres (`OXPLOY_TEST_DATABASE_URL`, `KACHE_BLAZE=false`), the Verify grep still prints exactly the frozen-migration line, and the pre-removal tree (`git grep` at `0e6b270^`) carries exactly the claimed 34 real gates — 37 textual matches minus the Cargo.toml comment, the `routers/mod.rs` doc comment and the frozen migration prose; the gate citation above is re-pointed to `billing.rs:13`, where the cfg lives after later edits to the file | — |
| IAM-026 | Disable public registration | C | 🟡 | Implemented in the commit of P14.S03 on 2026-12-08: added `web_server_settings.is_registration_enabled` (`m20261208_000013_add_account_lifecycle_columns.rs`), `GET`/`PUT /settings/registration` plus `GET`/`PATCH /settings` fields, `403` enforcement on `POST /auth/register` and OAuth auto-signup while allowing first-admin signup (`user_count == 0`) and valid invitations (via `invitation_token` or `POST /auth/accept-invitation` with password), and admin-only `POST /users/with-credentials`. Not yet verified: that is the final pass (D-21). | P14.S03 |
| IAM-027 | Force password reset | C | 🟡 | Implemented in the commit of P14.S03 on 2026-12-08: added `user.force_password_reset` (`m20261208_000013_add_account_lifecycle_columns.rs`), `POST /admin/users/{id}/force-password-reset` (revoking live sessions), `LoginResponse.force_password_reset`, an `AuthUser` extractor gate blocking every session/API-key route with 403 except `POST /users/change-password`, `POST /auth/force-password-reset`, and `POST /auth/logout`, and atomic clearing on password change/reset. Not yet verified: that is the final pass (D-21). | P14.S03 |
| IAM-028 | Whitelabel | D | ✅ | `core/crates/oxploy-api/src/routers/whitelabel.rs`: settings persist in `web_server_settings.whitelabeling_config` (the in-memory store is gone), `GET /whitelabel/public` serves the login page with no session, logo/favicon uploads are validated by magic bytes and size (PNG/SVG/ICO, 2 MiB/512 KiB) with SVG active content rejected (script, `on*=` handlers, `javascript:`/`data:` URIs, foreignObject, entities), and the files are served at `GET /whitelabel/logo`/`favicon`. The SVG scan runs on the raw text plus two decoded views — numeric character references (`&#106;avascript:`) expanded to what the browser's XML parser sees, then URL-stripped controls removed (`java&#9;script:`) — so encoded spellings are rejected too (final-audit fix; the raw substring scan let them through to the unauthenticated serve path). A second final-audit fix closed an orphaned-file leak in `store_image`: the new branding file was written before the settings row was saved, and a failed save left the unreferenced ULID-named file on disk forever (no row pointed at it, no cleanup path, accumulating across repeated failed saves); any failure between the file write and the successful save now removes the file again before propagating (covers a failing `load_stored` as well as `save_stored`). Proven on the wire by `core/crates/oxploy-api/tests/whitelabel_api_tests.rs` (17 tests, real Postgres; default build since IAM-025/P14.S02 removed the gate): settings and an uploaded logo read back from a fresh `AppState` over the same DB (restart), script/event-handler/`javascript:`/`data:`/char-ref-encoded SVGs get 400, wrong-magic and oversized files get 400, member PUT/POST gets 403; the 17th test injects a `web_server_settings` BEFORE UPDATE trigger (so the upload's save fails after the file write while the load still succeeds) and asserts the honest 500, an empty branding dir and the previously saved settings intact — red on the pre-fix tree (the orphaned `.svg` was left behind), green after; plus 5 unit tests on the validators and the reference decoder. UI recorded in P17 (UI-020). Honesty re-audit 2026-11-17: persistence, the no-session public routes, the magic-byte/size limits and the char-ref decoder re-verified in code, and the test files carry exactly the claimed 16 + 5 tests; the Postgres-backed wire tests themselves were not re-run (no Docker or Postgres on this machine). P14.S02 (2026-11-18) re-ran all 16 wire tests green in the default build against real Postgres; the 2026-11-18 orphan-file fix re-ran the file at 17 green on real Postgres (OXPLOY_TEST_DATABASE_URL=postgres://oxploy@127.0.0.1:55432/postgres) | — |
| IAM-029 | API IP allow-list | C | 🟡 | Implemented in the commit of P14.S04 on 2026-12-08: added `web_server_settings.api_allowed_ips` with IPv4/IPv6/CIDR validation and matching in `oxploy-domain`, `GET`/`PUT /settings/api-ip-allowlist` plus `GET`/`PATCH /settings` integration, fail-closed enforcement for API token requests in `extractors.rs`, and the CLI recovery command `oxploy clear-api-ip-allowlist` (`reset-api-ip-allowlist`). Not yet verified: that is the final pass (D-21). | P14.S04 |
| IAM-030 | Team delete and cleanup | C | 🟡 | Implemented in the commit of P14.S03 on 2026-12-08: added `GET /organizations/{id}/delete-preview` listing every resource to be removed plus `confirmation_text`, and updated `DELETE /organizations/{id}` (`core/crates/oxploy-api/src/routers/organization.rs`) to require typed `confirm_name` matching the organization name and transactionally purge all org-owned projects, services, databases, servers, keys, registries, providers, notifications, schedules, memberships, invitations, and session bindings. Not yet verified: that is the final pass (D-21). | P14.S03 |
| IAM-031 | Project and environment access tiers | C | 🟡 | Implemented on 2026-12-08: added `AccessTier` (`read`, `deploy`, `write`, `admin`) in `oxploy-domain`, `member.environment_access_tiers` JSONB column via forward migration `m20261208_000012`, `update_member_permissions` support, and `AuthUser::require_environment_access` enforcement. Not yet verified: that is the final pass (D-21). | P14.S01 |
| IAM-032 | User groups with permission assignment | K | 🟡 | Implemented in the commit of P14.S10 on 2026-12-08: tables `user_group` and `user_group_member` (forward migration `m20261208_000018`) hold `"resource:action"` permissions, cut to what an admin may do, and capabilities; every organization has a built-in `everyone` group, created with the organization and backfilled by the migration, and `/organizations/{id}/groups` with `/{group_id}/members` lets an admin of the organization create, change and delete groups and add or remove users. The grants are read from the database on each request, so leaving a group holds from the next request on. Not yet verified: that is the final pass (D-21). | P14.S10 |
| IAM-033 | Per-resource capabilities: logs, inspect, terminal, attach, processes | K | 🟡 | Implemented in the commit of P14.S10 on 2026-12-08: `Capability` (`logs`, `inspect`, `terminal`, `attach`, `processes`) on `CapabilityResource` (`server`, `application`, `compose`, `database`, `redis`, `deployment`) is held through groups, `GET /capabilities` returns the matrix of valid pairs, and `AuthUser::require_capability` guards application, compose and deployment logs, the server journal and process list, container logs, inspect and terminals (a container is mapped to the managed resource it belongs to, else to the server) and pointing a resource at a server when it is created or moves. The `everyone` group is seeded with what a member could already read (`logs`, `inspect`, and `processes` on the server) and with no `terminal` and no `attach`. Not yet verified: that is the final pass (D-21). | P14.S10 |
| IAM-034 | Service users with their own API keys | K | 🟡 | Implemented in the commit of P14.S10 on 2026-12-08: a `service_user` row marks a `user` that is a `member` of one organization with no membership flags, which an admin of the organization creates at `POST /organizations/{id}/service-users` and manages with `GET`, `PATCH`, `DELETE` and `GET`/`POST /{user_id}/api-keys`. Its keys hold only what its groups grant, it has no password, `create_full_session` refuses it a session so no sign-in method or impersonation reaches it, and it keeps the `member` role. Not yet verified: that is the final pass (D-21). | P14.S10 |
| IAM-035 | Step-up confirmation for destructive actions | PT | ❌ | `ref/pier/crates/pier-core/src/api/security.rs`, `ref/temps/crates/temps-auth` | P14.S11 |
| IAM-036 | CLI login through the browser | PT | ❌ | `ref/pier/crates/pier-core/src/api/npm_web_login.rs`, `ref/temps/crates/temps-auth` | P14.S11 |
| IAM-037 | First-run setup token | P | ❌ | A fresh panel makes the first signup an admin, with no token: `core/crates/oxploy-api/src/routers/auth.rs:208`. Pier: `ref/pier/crates/pier-core/src/auth/setup_token.rs` | P14.S11 |
| IAM-038 | Audit middleware wired and recording | O | ✅ | Found by the P14.S02 wire test: the audit layer sat INSIDE `nest("/api/v1", …)`, which strips the prefix before an inner layer sees the request, so its `path.starts_with("/api/v1/")` check (`middleware/audit.rs`) never matched and the layer had recorded nothing since the cloud-gated days (nothing exercised it). Fixed by applying it to the outer router in `app()` (`core/crates/oxploy-api/src/lib.rs`), where full paths are visible. Proven by `audit_layer_records_mutations_in_the_default_build` in `core/crates/oxploy-api/tests/no_cloud_gate_tests.rs`: a POST through `app()` lands a `create`/`Organization` row in `audit_log` on real Postgres (red before the fix). Round-2 honesty re-audit (2026-11-19): that test re-ran green in the `no_cloud_gate_tests` run (5/5, shared real Postgres), and the layer still sits on the outer router in `app()` (`core/crates/oxploy-api/src/lib.rs:108-111`), applied after `.nest("/api/v1", …)` so full paths are visible | — |
| IAM-039 | The first admin is a member of an organization | D | 🟡 | Implemented on 2026-12-08: `create_organization` inserts an owner `member` row (`is_default = true`, all `can_* = true`) in the same transaction, and `POST /admin/setup` creates a `"Default Organization"` owned by the first admin. Not yet verified: that is the final pass (D-21). | P14.S01 |

## Steps

### P14.S01 — Prove and finish authorization
- **Features:** IAM-008, IAM-009, IAM-031, IAM-039
- **Depends on:** P01.S01
- **Files:** `core/crates/oxploy-auth/tests/rbac_matrix.rs`
- **Do:** Generate a route table from the router. Fail a test if any non-public route has no permission check, using a checked-in allow-list of public routes. Run the matrix as owner, admin, member, and member with scoped access. Make every list and get filter by organization and resource access, and return 404, not 403, for another organization's IDs. Add environment-level access tiers. `assign_permissions`, the `can_access_to_*` flags and the server list for permission assignment on `implementation` (P00.S07) show the shape to rebuild on HEAD's permission resolver. The owner of an organization and the first admin have no membership row today (IAM-039): make the owner a member when the organization is made, so `GET /organizations/mine` and the member list see them and the matrix has an owner to run as.
- **Acceptance:** A new route with no permission check fails CI. A scoped member sees only allowed projects. No cross-org read succeeds in any route.
- **Verify:** `cargo test -p oxploy-api rbac_ && just e2e rbac_denied`
- **Size:** L
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Verification should first add and run the route-table RBAC matrix test (`rbac_matrix.rs`) across owner/admin/member/scoped-member roles, confirm 404 on cross-org IDs, and verify `GET /organizations/mine` right after `POST /admin/setup`.

### P14.S02 — Remove the cloud gate
- **Features:** IAM-025
- **Depends on:** P00.S05, P00.S06
- **Do:** Remove `cfg(feature = "cloud")` from everything except Stripe, which moves to P19. Self-hosted users get the whole product, per [D-02](../decisions.md#locked-decisions).
- **Acceptance:** `grep -rn 'feature = "cloud"' core/crates` matches only the billing module. The default build exposes these routes and tests pass.
- **Verify:** `grep -rn 'feature = "cloud"' core/crates | grep -v billing` prints nothing.
- **Size:** S

### P14.S03 — Account lifecycle
- **Features:** IAM-022, IAM-026, IAM-027, IAM-030
- **Depends on:** P14.S01
- **Refs:** `ref/coolify/app/Actions/User/DeleteUserAccount.php`, `ref/coolify/app/Actions/Team/DeleteTeam.php`
- **Do:** Add account deletion with an emailed code, blocked for sole owners until ownership transfers. Team deletion lists the resources to be removed, and requires a typed confirm. Add a registration toggle: when off, invitations still work and the first admin can still register. Add force-password-reset: on next login, the user can do nothing else until they change it. `create_user_with_credentials` on `implementation` (P00.S07) covers the admin-created user once registration is off.
- **Acceptance:** A sole owner cannot delete their account. Deletion removes sessions and tokens. Disabled registration returns 403, and invites still succeed.
- **Verify:** `cargo test -p oxploy-api account_lifecycle_`
- **Size:** M
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first by writing and running `account_lifecycle_` tests against real Postgres covering sole-owner deletion refusal (409) and post-transfer deletion with emailed code removing sessions and API keys, disabled registration returning 403 while first-admin signup, invites, and `POST /users/with-credentials` succeed, force-password-reset blocking non-exempt endpoints with 403 until password change, and organization deletion preview + typed `confirm_name` transactional cleanup.

### P14.S04 — Token scopes and limits
- **Features:** IAM-012, IAM-013, IAM-029
- **Depends on:** P14.S01, P13.S01
- **Refs:** `ref/coolify/app/Jobs/ApiTokenExpirationWarningJob.php`, `ref/coolify/app/Models/PersonalAccessToken.php`
- **Do:** Add scopes per token: `read`, `read:sensitive`, `write`, `deploy`, `root`. Existing tokens get `root` and a warning. A token never exceeds its owner's rights. Mask secrets in responses without `read:sensitive`. Warn 7 days before expiry. Enforce the IP allow-list for API tokens, with a recovery path through the CLI.
- **Acceptance:** A `read` token gets 403 on writes. A `deploy` token can deploy and cannot read env values. The CLI can clear a bad allow-list.
- **Verify:** `cargo test -p oxploy-api token_scopes_`
- **Size:** M
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first by writing and running `token_scopes_` wire tests against real Postgres covering `read` returning 403 on writes, `deploy` deploying while denied on env reads, secret masking without `read:sensitive` vs unmasked with `read:sensitive`/`root`, owner-rights ceiling and legacy-root warning, 7-day/24-hour `ApiTokenExpiring` notifications, and IP allow-list enforcement plus `oxploy clear-api-ip-allowlist` recovery.

### P14.S05 — More OAuth providers
- **Features:** IAM-015
- **Depends on:** P14.S01
- **Refs:** `ref/coolify/app/Models/OauthSetting.php`, `ref/coolify/bootstrap/helpers/socialite.php`
- **Do:** Make the OAuth code table-driven and add the eight providers, storing per-provider settings encrypted. Link accounts only by verified email, to stop takeover through an unverified address.
- **Acceptance:** Each provider signs in against a fake endpoint. An unverified email from a provider does not link to an existing account.
- **Verify:** `cargo test -p oxploy-api oauth_`
- **Size:** M
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first by writing and running `oauth_` wire tests against real Postgres and a local fake OAuth HTTP endpoint for all 10 providers (GitHub, Google, Azure, Authentik, Clerk, Zitadel, GitLab, Bitbucket, Discord, Infomaniak), confirming encrypted DB storage (`enc:` without plaintext secret), refusing unverified emails from linking to existing accounts (403), and checking migration append-only ledger validation.

### P14.S06 — SAML
- **Features:** IAM-017
- **Depends on:** P14.S01, P00.S05
- **Do:** Implement SP-initiated SAML 2.0 with a maintained library, or leave it behind OIDC if none is sound: review the options first. XML signature handling is a classic source of serious bugs, so signature wrapping and replay tests are required. Check a test identity provider such as Keycloak in E2E.
- **Acceptance:** Sign-in works with Keycloak in E2E. Tampered assertions, wrong audience and replays are rejected.
- **Verify:** `just e2e saml_keycloak`
- **Size:** L
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first by writing and running SAML XML signature wrapping (XSW), tampered assertion, wrong audience, and replay tests against `oxploy-auth::saml` and `POST /api/v1/sso/{provider_id}/acs`, plus implementing and running the `just e2e saml_keycloak` scenario against Keycloak.

### P14.S07 — Finish SCIM
- **Features:** IAM-020
- **Depends on:** P14.S02
- **Do:** Implement SCIM 2.0 per RFC 7643 and RFC 7644: Users with filter and pagination, plus Groups mapped to roles. Provider tokens are hashed. Deprovisioning disables the user and ends their sessions.
- **Acceptance:** A SCIM conformance run passes for the implemented resources. A deprovisioned user's session ends within 30 seconds.
- **Verify:** `cargo test -p oxploy-api scim_`
- **Size:** M
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first with the independent conformance runner against a bound provider, then `cargo test -p oxploy-api scim_`: the deprovisioning reads of RFC 7644 §3.6 (404 on GET and a repeated DELETE, left out of the list and the groups, re-create reactivates) and the new `PUT /Users/{id}` have no test yet.

### P14.S08 — Passkeys
- **Features:** IAM-021
- **Depends on:** P14.S01
- **Refs:** `ref/coolify/app/Livewire/Profile/Passkeys.php`
- **Do:** Use the `webauthn-rs` crate for register, sign in, list, rename and remove. Add an instance toggle. A user cannot remove their last sign-in method.
- **Acceptance:** Register and sign in pass with a virtual authenticator in a browser test. Removing the last method is refused.
- **Verify:** `cd admin && bunx playwright test passkeys`
- **Size:** M
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first against real Postgres with a WebAuthn virtual authenticator, and after the P17.S09 passkey page exists: `start_passkey_registration` asks for no resident key, so sign-in is by email and the browser test must type the email first.

### P14.S09 — Whitelabel
- **Features:** IAM-028
- **Depends on:** P00.S05
- **Do:** Design from the behaviour: stored settings for name, logo, favicon and colors, and a public read for the login page. Validate logos by type and size and strip active content from SVG. Remove the in-memory store.
- **Acceptance:** Settings survive a restart. An SVG with a script is rejected or sanitized.
- **Verify:** `cargo test -p oxploy-api whitelabel_`
- **Size:** S

### P14.S10 — Groups, capabilities and service users
- **Features:** IAM-032, IAM-033, IAM-034
- **Depends on:** P14.S01
- **Do:** Add groups, including an everyone group, that hold permissions. Add capability flags per resource, so a user can read logs without getting a terminal. Add non-login service users with their own keys. Design from Komodo's docs only, because its code is GPL.
- **Acceptance:** A matrix test covers each capability for each resource type. A service user's key works and it cannot log in. Removing a user from a group takes effect on the next request.
- **Verify:** `cargo test -p oxploy-api rbac_matrix`
- **Size:** L
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first on real Postgres that the migration gives every organization its `everyone` group, that a member whose group grants `application.logs` and no `terminal` reads application logs and gets `403` on a container terminal, and that a service user's key works while `POST /auth/login` with its address gets `401`.

### P14.S11 — Stronger authentication
- **Features:** IAM-035, IAM-036, IAM-037
- **Depends on:** P14.S01
- **Do:** Generate a setup token at install, print it once, and require it for the first admin, so nobody else can claim a fresh panel. Add an optional password or 2FA re-check on delete and on other destructive actions. Add a browser approval flow for the CLI. `is_first_run` and `create_admin_user` on `implementation` (P00.S07), with their five tests, are the precondition.
- **Acceptance:** Registering the first admin without the token gets `403`. A delete without the re-check gets `403` when the setting is on. A CLI login completes through a browser approval, and an unapproved session times out.
- **Verify:** `just e2e setup_token step_up cli_login`
- **Size:** M
