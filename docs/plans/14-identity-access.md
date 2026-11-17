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
| IAM-008 | Permission checks on routes | DC | 🟡 | 510 `require_permission` calls; live: anonymous gets 401, and a member gets 403 on create. No test proves all routes are covered | P14.S01 |
| IAM-009 | Resource-level member access | D | 🟡 | Written at `core/crates/oxploy-api/src/routers/organization.rs:547`. Live: a member with no project access read an app by id | P14.S01 |
| IAM-010 | Custom roles | D | ✅ | `core/crates/oxploy-api/src/routers/custom_role.rs:243`; pending P00.S05 review | — |
| IAM-011 | API keys with expiry | DC | ✅ | `core/crates/oxploy-api/src/routers/api_key.rs:25`; hashed, constant-time check | — |
| IAM-012 | API token scopes | C | ❌ | Coolify abilities (`read`, `write`, `deploy`); keys here act as the full user | P14.S04 |
| IAM-013 | Token expiry warning | C | ❌ | Coolify `ApiTokenExpirationWarningJob` | P14.S04 |
| IAM-014 | OAuth: GitHub and Google | DC | ✅ | `core/crates/oxploy-api/src/routers/auth.rs:863` | — |
| IAM-015 | OAuth: Azure, Authentik, Clerk, Zitadel, GitLab, Bitbucket, Discord, Infomaniak | C | ❌ | Coolify `OauthSetting`; only two providers here | P14.S05 |
| IAM-016 | Generic OIDC SSO | DC | ✅ | `core/crates/oxploy-api/src/routers/sso.rs:244`; secrets encrypted | — |
| IAM-017 | SAML SSO | D | ❌ | Always stored empty: `core/crates/oxploy-api/src/routers/sso.rs:152`. No SAML flow exists | P14.S06 |
| IAM-018 | Enforce SSO | D | ✅ | `core/crates/oxploy-api/src/routers/sso.rs:577` | — |
| IAM-019 | Trusted origins | D | ✅ | `core/crates/oxploy-api/src/routers/sso.rs:647` | — |
| IAM-020 | SCIM provisioning | D | 🟡 | `core/crates/oxploy-api/src/routers/scim.rs`, rewritten from RFC 7643/7644 (P00.S05); handlers proven on the wire by `core/crates/oxploy-api/tests/scim_api_tests.rs` (cloud-gated, 7 tests): POST /Users answers 201 + Location, `"active": false` persists a banned user and the 201 reports inactive (audit-1 fix: the body was built from the stale pre-ban model and said active), the default is active, no bearer token gets 401, and an unbound provider gets 403 on create too (final-audit fix: create was the one handler not failing closed — it provisioned users joined to no organization); GET /Users lists only members of the provider organization, a `userName eq` filter cannot reach other tenants' users, and an unbound provider gets 403 (audit-1 fix: it enumerated every platform user, cross-tenant). Still missing: only Users, no pagination, no Groups, deprovisioning does not end sessions | P14.S07 |
| IAM-021 | Passkeys | DC | ❌ | Table only: `core/crates/oxploy-infra/src/db/entities/passkey.rs` | P14.S08 |
| IAM-022 | Account deletion | DC | ❌ | Dokploy `deleteAccount`, Coolify `DeleteUserAccount`; no route | P14.S03 |
| IAM-023 | Ban a user and impersonate | D | ✅ | `core/crates/oxploy-api/src/routers/admin.rs:56` | — |
| IAM-024 | Audit log: write, list, export | DC | ✅ | `core/crates/oxploy-api/src/middleware/audit.rs:120`; `core/crates/oxploy-api/src/routers/audit_log.rs:78` | — |
| IAM-025 | Turn off the cloud-only gates | O | ❌ | 34 `cfg(feature = "cloud")` sites hide SCIM, SSO and more: `core/crates/oxploy-api/src/routers/mod.rs:12` | P14.S02 |
| IAM-026 | Disable public registration | C | ❌ | Coolify `is_registration_enabled` | P14.S03 |
| IAM-027 | Force password reset | C | ❌ | Coolify `ForcePasswordReset` | P14.S03 |
| IAM-028 | Whitelabel | D | ✅ | `core/crates/oxploy-api/src/routers/whitelabel.rs`: settings persist in `web_server_settings.whitelabeling_config` (the in-memory store is gone), `GET /whitelabel/public` serves the login page with no session, logo/favicon uploads are validated by magic bytes and size (PNG/SVG/ICO, 2 MiB/512 KiB) with SVG active content rejected (script, `on*=` handlers, `javascript:`/`data:` URIs, foreignObject, entities), and the files are served at `GET /whitelabel/logo`/`favicon`. The SVG scan runs on the raw text plus two decoded views — numeric character references (`&#106;avascript:`) expanded to what the browser's XML parser sees, then URL-stripped controls removed (`java&#9;script:`) — so encoded spellings are rejected too (final-audit fix; the raw substring scan let them through to the unauthenticated serve path). Proven on the wire by `core/crates/oxploy-api/tests/whitelabel_api_tests.rs` (16 tests, real Postgres, `--features cloud` — the gate itself is IAM-025): settings and an uploaded logo read back from a fresh `AppState` over the same DB (restart), script/event-handler/`javascript:`/`data:`/char-ref-encoded SVGs get 400, wrong-magic and oversized files get 400, member PUT/POST gets 403; plus 5 unit tests on the validators and the reference decoder. UI recorded in P17 (UI-020). Honesty re-audit 2026-11-17: persistence, the no-session public routes, the magic-byte/size limits and the char-ref decoder re-verified in code, and the test files carry exactly the claimed 16 + 5 tests; the Postgres-backed wire tests themselves were not re-run (no Docker or Postgres on this machine) | — |
| IAM-029 | API IP allow-list | C | ❌ | Coolify `allowed_ip_ranges` | P14.S04 |
| IAM-030 | Team delete and cleanup | C | ❌ | Coolify `DeleteTeam`, `DeleteTeamData`; org delete is guarded but leaves resources | P14.S03 |
| IAM-031 | Project and environment access tiers | C | ❌ | Coolify `AccessLevel`, `AccessScope` | P14.S01 |
| IAM-032 | User groups with permission assignment | K | ❌ | `ref/komodo/client/core/rs/src/api/write/user_group.rs` | P14.S10 |
| IAM-033 | Per-resource capabilities: logs, inspect, terminal, attach, processes | K | ❌ | `ref/komodo/docsite/docs/configuration/permissioning.md` | P14.S10 |
| IAM-034 | Service users with their own API keys | K | ❌ | `ref/komodo/client/core/rs/src/api/write/api_key.rs`, `ref/komodo/client/core/rs/src/api/write/user.rs` | P14.S10 |
| IAM-035 | Step-up confirmation for destructive actions | PT | ❌ | `ref/pier/crates/pier-core/src/api/security.rs`, `ref/temps/crates/temps-auth` | P14.S11 |
| IAM-036 | CLI login through the browser | PT | ❌ | `ref/pier/crates/pier-core/src/api/npm_web_login.rs`, `ref/temps/crates/temps-auth` | P14.S11 |
| IAM-037 | First-run setup token | P | ❌ | A fresh panel makes the first signup an admin, with no token: `core/crates/oxploy-api/src/routers/auth.rs:208`. Pier: `ref/pier/crates/pier-core/src/auth/setup_token.rs` | P14.S11 |

## Steps

### P14.S01 — Prove and finish authorization
- **Features:** IAM-008, IAM-009, IAM-031
- **Depends on:** P01.S01
- **Files:** `core/crates/oxploy-auth/tests/rbac_matrix.rs`
- **Do:** Generate a route table from the router. Fail a test if any non-public route has no permission check, using a checked-in allow-list of public routes. Run the matrix as owner, admin, member, and member with scoped access. Make every list and get filter by organization and resource access, and return 404, not 403, for another organization's IDs. Add environment-level access tiers.
- **Acceptance:** A new route with no permission check fails CI. A scoped member sees only allowed projects. No cross-org read succeeds in any route.
- **Verify:** `cargo test -p oxploy-api rbac_ && just e2e rbac_denied`
- **Size:** L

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
- **Do:** Add account deletion with an emailed code, blocked for sole owners until ownership transfers. Team deletion lists the resources to be removed, and requires a typed confirm. Add a registration toggle: when off, invitations still work and the first admin can still register. Add force-password-reset: on next login, the user can do nothing else until they change it.
- **Acceptance:** A sole owner cannot delete their account. Deletion removes sessions and tokens. Disabled registration returns 403, and invites still succeed.
- **Verify:** `cargo test -p oxploy-api account_lifecycle_`
- **Size:** M

### P14.S04 — Token scopes and limits
- **Features:** IAM-012, IAM-013, IAM-029
- **Depends on:** P14.S01, P13.S01
- **Refs:** `ref/coolify/app/Jobs/ApiTokenExpirationWarningJob.php`, `ref/coolify/app/Models/PersonalAccessToken.php`
- **Do:** Add scopes per token: `read`, `read:sensitive`, `write`, `deploy`, `root`. Existing tokens get `root` and a warning. A token never exceeds its owner's rights. Mask secrets in responses without `read:sensitive`. Warn 7 days before expiry. Enforce the IP allow-list for API tokens, with a recovery path through the CLI.
- **Acceptance:** A `read` token gets 403 on writes. A `deploy` token can deploy and cannot read env values. The CLI can clear a bad allow-list.
- **Verify:** `cargo test -p oxploy-api token_scopes_`
- **Size:** M

### P14.S05 — More OAuth providers
- **Features:** IAM-015
- **Depends on:** P14.S01
- **Refs:** `ref/coolify/app/Models/OauthSetting.php`, `ref/coolify/bootstrap/helpers/socialite.php`
- **Do:** Make the OAuth code table-driven and add the eight providers, storing per-provider settings encrypted. Link accounts only by verified email, to stop takeover through an unverified address.
- **Acceptance:** Each provider signs in against a fake endpoint. An unverified email from a provider does not link to an existing account.
- **Verify:** `cargo test -p oxploy-api oauth_`
- **Size:** M

### P14.S06 — SAML
- **Features:** IAM-017
- **Depends on:** P14.S01, P00.S05
- **Do:** Implement SP-initiated SAML 2.0 with a maintained library, or leave it behind OIDC if none is sound: review the options first. XML signature handling is a classic source of serious bugs, so signature wrapping and replay tests are required. Check a test identity provider such as Keycloak in E2E.
- **Acceptance:** Sign-in works with Keycloak in E2E. Tampered assertions, wrong audience and replays are rejected.
- **Verify:** `just e2e saml_keycloak`
- **Size:** L

### P14.S07 — Finish SCIM
- **Features:** IAM-020
- **Depends on:** P14.S02
- **Do:** Implement SCIM 2.0 per RFC 7643 and RFC 7644: Users with filter and pagination, plus Groups mapped to roles. Provider tokens are hashed. Deprovisioning disables the user and ends their sessions.
- **Acceptance:** A SCIM conformance run passes for the implemented resources. A deprovisioned user's session ends within 30 seconds.
- **Verify:** `cargo test -p oxploy-api scim_`
- **Size:** M

### P14.S08 — Passkeys
- **Features:** IAM-021
- **Depends on:** P14.S01
- **Refs:** `ref/coolify/app/Livewire/Profile/Passkeys.php`
- **Do:** Use the `webauthn-rs` crate for register, sign in, list, rename and remove. Add an instance toggle. A user cannot remove their last sign-in method.
- **Acceptance:** Register and sign in pass with a virtual authenticator in a browser test. Removing the last method is refused.
- **Verify:** `cd admin && bunx playwright test passkeys`
- **Size:** M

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

### P14.S11 — Stronger authentication
- **Features:** IAM-035, IAM-036, IAM-037
- **Depends on:** P14.S01
- **Do:** Generate a setup token at install, print it once, and require it for the first admin, so nobody else can claim a fresh panel. Add an optional password or 2FA re-check on delete and on other destructive actions. Add a browser approval flow for the CLI.
- **Acceptance:** Registering the first admin without the token gets `403`. A delete without the re-check gets `403` when the setting is on. A CLI login completes through a browser approval, and an unapproved session times out.
- **Verify:** `just e2e setup_token step_up cli_login`
- **Size:** M
