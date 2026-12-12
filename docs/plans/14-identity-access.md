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
| IAM-008 | Permission checks on routes | DC | ✅ | `rbac_route_table_anonymous_gets_are_refused` + `rbac_scoped_member_matrix_and_cross_org_404` in `core/crates/oxploy-api/tests/identity_p14_tests.rs`: every OpenAPI GET refuses anonymous callers except the checked-in public allow-list, and owner/admin/member/scoped-member reads are matrix-tested on real Postgres (2026-12-12). | — |
| IAM-009 | Resource-level member access | D | ✅ | Same matrix test: a scoped member sees only its project/environment (`GET /projects` filtered), cross-org and out-of-scope reads answer 404, and application deploy/stop/start lifecycle handlers now enforce `require_env_and_service_access` (they previously checked only the base permission) — `core/crates/oxploy-api/tests/identity_p14_tests.rs`, real Postgres 2026-12-12. | — |
| IAM-010 | Custom roles | D | ✅ | `core/crates/oxploy-api/src/routers/custom_role.rs:243`; pending P00.S05 review | — |
| IAM-011 | API keys with expiry | DC | ✅ | `core/crates/oxploy-api/src/routers/api_key.rs:25`; hashed, constant-time check | — |
| IAM-012 | API token scopes | C | ✅ | `token_scopes_read_deploy_masking_and_owner_ceiling` in `core/crates/oxploy-api/tests/identity_s04_tests.rs`: read token 403 on writes, deploy token deploys (202) but env reads 403, env values masked without `read:sensitive` and unmasked with it, member root token still refused admin/project-create (owner ceiling), legacy key shows scopes `[root]` + warning. Real Postgres, 2026-12-12. | — |
| IAM-013 | Token expiry warning | C | ✅ | `token_scopes_expiry_warning_fires_once`: `POST /api-keys/check-expiry` warns a 30-day token expiring in 3 days once (atomic `expiration_warning_sent_at` claim) and the second sweep warns 0. Real Postgres, 2026-12-12. | — |
| IAM-014 | OAuth: GitHub and Google | DC | ✅ | `core/crates/oxploy-api/src/routers/auth.rs:863` | — |
| IAM-015 | OAuth: Azure, Authentik, Clerk, Zitadel, GitLab, Bitbucket, Discord, Infomaniak | C | 🟡 | Implemented in the commit of P14.S05 on 2026-12-08: added table-driven 10-provider registry (`oxploy-domain::oauth::OAUTH_PROVIDERS`), forward migration `m20261208_000015_create_oauth_provider_settings.rs` storing AES-256-GCM encrypted per-provider configs (`enc:...`) rotated by `oxploy migrate-secret`, admin/public OAuth settings endpoints (`/settings/oauth`, `/settings/oauth/{provider}`, `/auth/oauth/providers`), and strict provider-verified email linking in `routers/auth.rs` with issuer-scoped account identities. Not yet verified: that is the final pass (D-21). | P14.S05 |
| IAM-016 | Generic OIDC SSO | DC | ✅ | `core/crates/oxploy-api/src/routers/sso.rs:244`; secrets encrypted | — |
| IAM-017 | SAML SSO | D | 🟡 | Implemented in the commit of P14.S06 on 2026-12-08: after reviewing `samael` (native xmlsec1/libxml2 FFI), `saml` (alpha), and `saml-rs` 0.8.0 (`bergshamra` `aws-lc`), built SP-initiated SAML 2.0 in `oxploy-auth::saml`, `oxploy-domain::sso`, `oxploy-api::routers::sso` (`GET /sso/{provider_id}/metadata`, `GET /sso/{provider_id}/login`, `POST /sso/{provider_id}/acs`, encrypted SP keys rotated by `oxploy migrate-secret`), and forward migration `m20261208_000016_create_saml_state_tables.rs` for atomic single-use pending requests and durable replay protection. Not yet verified: that is the final pass (D-21). | P14.S06 |
| IAM-018 | Enforce SSO | D | ✅ | `core/crates/oxploy-api/src/routers/sso.rs:577` | — |
| IAM-019 | Trusted origins | D | ✅ | `core/crates/oxploy-api/src/routers/sso.rs:647` | — |
| IAM-020 | SCIM provisioning | D | 🟡 | Implemented in the commit of P14.S07 on 2026-12-08: `/api/v1/scim/v2` serves Users with the `userName eq` filter and `startIndex`/`count` pagination, `GET`/`POST`/`PUT` (replaces `active`)/`DELETE` on `/Users/{id}`, and Groups that are the organization's `admin` and `member` roles (list, get, create, PATCH `members`), all scoped to the provider's organization behind a hashed bearer token; deprovisioning bans the account, revokes its sessions, and per RFC 7644 §3.6 the resource then answers 404, is left out of queries and groups, and creating its `userName` again reactivates it as a plain member. Remaining limits, each answered 4xx honestly: no PATCH on Users, no `/ServiceProviderConfig` discovery, no filter beyond `userName eq`, RFC 9457 errors instead of SCIM detail objects. Not yet verified: that is the final pass (D-21). | P14.S07 |
| IAM-021 | Passkeys | DC | 🟡 | Implemented in the commit of P14.S08 on 2026-12-08: `webauthn-rs` 0.5 in `oxploy-auth::passkey` and `core/crates/oxploy-api/src/routers/passkey.rs` gives `POST /auth/passkey/register/start` and `/finish`, `POST /auth/passkey/login/start` and `/finish`, `GET /users/me/passkeys` and `PATCH`/`DELETE /users/me/passkeys/{id}`, with challenges kept single-use in `passkey_challenge` (claimed under a row lock) and the instance toggle `web_server_settings.is_passkey_enabled` behind `GET`/`PUT /settings/passkeys` and the public `GET /auth/passkey/status` (forward migration `m20261208_000017`). Sign-in is by email, enforces user verification and skips the TOTP challenge; removing the last passkey of an account that has neither a password nor a linked provider gets 409. Not yet verified: that is the final pass (D-21). | P14.S08 |
| IAM-022 | Account deletion | DC | ✅ | `account_lifecycle_sole_owner_blocked_then_transfer_and_delete` in `core/crates/oxploy-api/tests/identity_s03_tests.rs`: sole owner refused 409 on request and confirm; after `transfer-ownership` the emailed-code flow (hashed code row asserted) deletes user, sessions and API keys; wrong code 400. Real Postgres, 2026-12-12. | — |
| IAM-023 | Ban a user and impersonate | D | ✅ | `core/crates/oxploy-api/src/routers/admin.rs:56` | — |
| IAM-024 | Audit log: write, list, export | DC | ✅ | `core/crates/oxploy-api/src/middleware/audit.rs:120`; `core/crates/oxploy-api/src/routers/audit_log.rs:78`. The middleware half was a dead layer until P14.S02 found and fixed it — see IAM-038 | — |
| IAM-025 | Turn off the cloud-only gates | O | ✅ | All 34 `cfg(feature = "cloud")` gates removed (P14.S02): SCIM, SSO forward-auth, license, whitelabel, the audit middleware and `oxploy-infra::gpu` compile in the default build. The one survivor is Stripe billing, renamed to an honestly-named `billing` feature (`#![cfg(feature = "billing")]` at `core/crates/oxploy-api/src/routers/billing.rs:13`, held for the P19.S01 decision under O-2); CI's feature job and its pinning test followed the rename. Proven red-first by `core/crates/oxploy-api/tests/no_cloud_gate_tests.rs` (5 tests, real Postgres): the default build answers 401/200 (never 404) on `/scim/v2/Users`, `/sso/forward-auth`, `/license`, `/whitelabel/logo` and `/whitelabel/public`, GPU status runs the real `nvidia-smi` probe (no more stub), the audit middleware records a mutation through `app()`, and billing 404s without the feature. The SCIM (7) and whitelabel (16) wire suites now run un-gated in the default build. The Verify grep prints exactly one line — a prose `//!` comment at `m20250907_000004_add_cloud_gated_tables.rs:10`, byte-frozen by the append-only ledger (D-16) and therefore uneditable; the pinned source-scan test enforces that this is the ONLY survivor by exact file/line/content. Round-2 honesty re-audit (2026-11-19): `cargo test -p oxploy-api --test no_cloud_gate_tests` re-ran green 5/5 on the shared real Postgres (`OXPLOY_TEST_DATABASE_URL`, `KACHE_BLAZE=false`), the Verify grep still prints exactly the frozen-migration line, and the pre-removal tree (`git grep` at `0e6b270^`) carries exactly the claimed 34 real gates — 37 textual matches minus the Cargo.toml comment, the `routers/mod.rs` doc comment and the frozen migration prose; the gate citation above is re-pointed to `billing.rs:13`, where the cfg lives after later edits to the file | — |
| IAM-026 | Disable public registration | C | ✅ | `account_lifecycle_registration_toggle_invites_and_admin_credentials`: `PUT /settings/registration` off -> `POST /auth/register` 403, invited registration still 200, admin `POST /users/with-credentials` 200 while a member gets 403. Real Postgres, 2026-12-12. | — |
| IAM-027 | Force password reset | C | ✅ | `account_lifecycle_force_password_reset_blocks_until_changed`: after admin force-reset, member routes answer 403 `password reset required`, same-password change refused 400, real change clears the block. Real Postgres, 2026-12-12. | — |
| IAM-028 | Whitelabel | D | ✅ | `core/crates/oxploy-api/src/routers/whitelabel.rs`: settings persist in `web_server_settings.whitelabeling_config` (the in-memory store is gone), `GET /whitelabel/public` serves the login page with no session, logo/favicon uploads are validated by magic bytes and size (PNG/SVG/ICO, 2 MiB/512 KiB) with SVG active content rejected (script, `on*=` handlers, `javascript:`/`data:` URIs, foreignObject, entities), and the files are served at `GET /whitelabel/logo`/`favicon`. The SVG scan runs on the raw text plus two decoded views — numeric character references (`&#106;avascript:`) expanded to what the browser's XML parser sees, then URL-stripped controls removed (`java&#9;script:`) — so encoded spellings are rejected too (final-audit fix; the raw substring scan let them through to the unauthenticated serve path). A second final-audit fix closed an orphaned-file leak in `store_image`: the new branding file was written before the settings row was saved, and a failed save left the unreferenced ULID-named file on disk forever (no row pointed at it, no cleanup path, accumulating across repeated failed saves); any failure between the file write and the successful save now removes the file again before propagating (covers a failing `load_stored` as well as `save_stored`). Proven on the wire by `core/crates/oxploy-api/tests/whitelabel_api_tests.rs` (17 tests, real Postgres; default build since IAM-025/P14.S02 removed the gate): settings and an uploaded logo read back from a fresh `AppState` over the same DB (restart), script/event-handler/`javascript:`/`data:`/char-ref-encoded SVGs get 400, wrong-magic and oversized files get 400, member PUT/POST gets 403; the 17th test injects a `web_server_settings` BEFORE UPDATE trigger (so the upload's save fails after the file write while the load still succeeds) and asserts the honest 500, an empty branding dir and the previously saved settings intact — red on the pre-fix tree (the orphaned `.svg` was left behind), green after; plus 5 unit tests on the validators and the reference decoder. UI recorded in P17 (UI-020). Honesty re-audit 2026-11-17: persistence, the no-session public routes, the magic-byte/size limits and the char-ref decoder re-verified in code, and the test files carry exactly the claimed 16 + 5 tests; the Postgres-backed wire tests themselves were not re-run (no Docker or Postgres on this machine). P14.S02 (2026-11-18) re-ran all 16 wire tests green in the default build against real Postgres; the 2026-11-18 orphan-file fix re-ran the file at 17 green on real Postgres (OXPLOY_TEST_DATABASE_URL=postgres://oxploy@127.0.0.1:55432/postgres) | — |
| IAM-029 | API IP allow-list | C | ✅ | `token_scopes_ip_allowlist_denies_and_cli_clear_recovers`: token from a non-listed address gets 403 while sessions pass; clearing the stored list (the `oxploy clear-api-ip-allowlist` service effect) restores the token. Real Postgres, 2026-12-12. | — |
| IAM-030 | Team delete and cleanup | C | ✅ | `account_lifecycle_organization_delete_preview_and_typed_confirm`: preview lists projects and `confirmation_text`; wrong `confirm_name` 422 removes nothing; correct name deletes the organization and its projects. Real Postgres, 2026-12-12. | — |
| IAM-031 | Project and environment access tiers | C | ✅ | Same matrix test: member with `environment_access_tiers {e1: read}` gets env list filtered to e1, deploy in e1 answers 403 naming the tier, deploy in e2/p2 answers 404 — `identity_p14_tests.rs` on real Postgres, 2026-12-12. | — |
| IAM-032 | User groups with permission assignment | K | 🟡 | Implemented in the commit of P14.S10 on 2026-12-08: tables `user_group` and `user_group_member` (forward migration `m20261208_000018`) hold `"resource:action"` permissions, cut to what an admin may do, and capabilities; every organization has a built-in `everyone` group, created with the organization and backfilled by the migration, and `/organizations/{id}/groups` with `/{group_id}/members` lets an admin of the organization create, change and delete groups and add or remove users. The grants are read from the database on each request, so leaving a group holds from the next request on. Not yet verified: that is the final pass (D-21). | P14.S10 |
| IAM-033 | Per-resource capabilities: logs, inspect, terminal, attach, processes | K | 🟡 | Implemented in the commit of P14.S10 on 2026-12-08: `Capability` (`logs`, `inspect`, `terminal`, `attach`, `processes`) on `CapabilityResource` (`server`, `application`, `compose`, `database`, `redis`, `deployment`) is held through groups, `GET /capabilities` returns the matrix of valid pairs, and `AuthUser::require_capability` guards application, compose and deployment logs, the server journal and process list, container logs, inspect and terminals (a container is mapped to the managed resource it belongs to, else to the server) and pointing a resource at a server when it is created or moves. The `everyone` group is seeded with what a member could already read (`logs`, `inspect`, and `processes` on the server) and with no `terminal` and no `attach`. Not yet verified: that is the final pass (D-21). | P14.S10 |
| IAM-034 | Service users with their own API keys | K | 🟡 | Implemented in the commit of P14.S10 on 2026-12-08: a `service_user` row marks a `user` that is a `member` of one organization with no membership flags, which an admin of the organization creates at `POST /organizations/{id}/service-users` and manages with `GET`, `PATCH`, `DELETE` and `GET`/`POST /{user_id}/api-keys`. Its keys hold only what its groups grant, it has no password, `create_full_session` refuses it a session so no sign-in method or impersonation reaches it, and it keeps the `member` role. Not yet verified: that is the final pass (D-21). | P14.S10 |
| IAM-035 | Step-up confirmation for destructive actions | PT | 🟡 | Implemented in the commit of P14.S11 on 2026-12-08: the instance toggle `web_server_settings.is_step_up_required` (off by default; `GET`/`PUT /settings/step-up`) makes every `DELETE` and the cleaning, pruning and restoring writes of a session carry a five-minute grant from `POST /auth/step-up`, which checks the password or a TOTP code, or get `403`. `oxploy_domain::step_up::is_destructive_request` says which requests those are, the session extractor enforces it and fails closed, and an API key, which cannot confirm, is held to its scopes alone; an account with neither a password nor 2FA (passkey only) cannot confirm. Not yet verified: that is the final pass (D-21). | P14.S11 |
| IAM-036 | CLI login through the browser | PT | 🟡 | Implemented in the commit of P14.S11 on 2026-12-08: `oxploy login --server <url>` starts a request at `POST /auth/cli/start`, prints the link and the user code, opens the browser and polls `POST /auth/cli/poll` until the signed-in browser answers `POST /auth/cli/approve` or `/deny` (`GET /auth/cli/request` shows what asks), and an approved request hands over an API key once, which the CLI saves to `~/.config/oxploy/config.json`. A request nobody answers runs out after ten minutes and the CLI gives up at its own deadline; the approval page `/cli-login` of the admin SPA is P17's (UI-027). Not yet verified: that is the final pass (D-21). | P14.S11 |
| IAM-037 | First-run setup token | P | 🟡 | Implemented in the commit of P14.S11 on 2026-12-08: `oxploy serve` makes a setup token the first time it starts on a panel without an administrator and prints it once (its SHA-256 in `setup_token`, forward migration `m20261208_000019`), `oxploy setup-token` prints a new one, and `POST /auth/register` and `POST /admin/setup` answer `403` without it and spend it with the first administrator. That administrator is made by `oxploy_infra::setup::create_admin_user` together with the Default Organization in one transaction, under a lock that lets one be made at a time; `is_first_run` and `create_admin_user` are taken from `implementation` (P00.S07) with their five tests, and `oxploy setup-admin` uses the same function. Verified 2026-12-10: `oxploy setup-token` prints the token alone on stdout (the CLI writes its logs to stderr), and the E2E `admin setup` passes with the token it reads from the last non-empty line; the smoke had answered `422 setup_token: length is greater than 128` because the info line was part of the value. | P14.S11 |
| IAM-038 | Audit middleware wired and recording | O | ✅ | Found by the P14.S02 wire test: the audit layer sat INSIDE `nest("/api/v1", …)`, which strips the prefix before an inner layer sees the request, so its `path.starts_with("/api/v1/")` check (`middleware/audit.rs`) never matched and the layer had recorded nothing since the cloud-gated days (nothing exercised it). Fixed by applying it to the outer router in `app()` (`core/crates/oxploy-api/src/lib.rs`), where full paths are visible. Proven by `audit_layer_records_mutations_in_the_default_build` in `core/crates/oxploy-api/tests/no_cloud_gate_tests.rs`: a POST through `app()` lands a `create`/`Organization` row in `audit_log` on real Postgres (red before the fix). Round-2 honesty re-audit (2026-11-19): that test re-ran green in the `no_cloud_gate_tests` run (5/5, shared real Postgres), and the layer still sits on the outer router in `app()` (`core/crates/oxploy-api/src/lib.rs:108-111`), applied after `.nest("/api/v1", …)` so full paths are visible | — |
| IAM-039 | The first admin is a member of an organization | D | ✅ | Matrix test: `create_organization` inserts the owner member row (`is_default`, role owner) seen in `GET /organizations/{id}/members` and `GET /organizations/mine` right after creation; S11 wire test proves the same for the first admin's Default Organization. Real Postgres, 2026-12-12. | — |
| IAM-040 | The trusted origins are stored and never checked | O | 🟡 | Implemented in the commit of P14.S12 on 2026-12-10: the list is the instance's (`web_server_settings.trusted_origins`, kept by `GET`/`PUT /sso/trusted-origins` for every administrator; the forward migration `m20261210_000001_move_trusted_origins_to_instance.rs` drops `user."trustedOrigins"` and what it held, which nothing ever checked) and `core/crates/oxploy-api/src/middleware/trusted_origins.rs`, a layer of the outer router, answers `403` to a write or a WebSocket whose `Origin` is neither the address the request was sent to (`X-Forwarded-Proto` and `Host`) nor on the list, which always holds the panel's own addresses (`admin_url`, `https://` and its host and its server's address, and each address its proxy routes to it). A `GET`, a `HEAD`, an `OPTIONS` and the SAML assertion consumer, which the page of the identity provider posts to from its own site, are not held, and a request without the header (the CLI, an API client) passes. Not yet verified: that is the final pass (D-21). | P14.S12 |

## Steps

### P14.S01 — Prove and finish authorization
- **Features:** IAM-008, IAM-009, IAM-031, IAM-039
- **Depends on:** P01.S01
- **Files:** `core/crates/oxploy-auth/tests/rbac_matrix.rs`
- **Do:** Generate a route table from the router. Fail a test if any non-public route has no permission check, using a checked-in allow-list of public routes. Run the matrix as owner, admin, member, and member with scoped access. Make every list and get filter by organization and resource access, and return 404, not 403, for another organization's IDs. Add environment-level access tiers. `assign_permissions`, the `can_access_to_*` flags and the server list for permission assignment on `implementation` (P00.S07) show the shape to rebuild on HEAD's permission resolver. The owner of an organization and the first admin have no membership row today (IAM-039): make the owner a member when the organization is made, so `GET /organizations/mine` and the member list see them and the matrix has an owner to run as. Done, 2026-12-12: `cargo test -p oxploy-api rbac_` green on real Postgres (route-table sweep + scoped matrix incl. the deploy lifecycle guard and the membership-filtered organization list); `just e2e rbac_denied` re-registered runnable with 404 expectations, evidence via the GitHub CI run named in the step report.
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
- **Do:** Add account deletion with an emailed code, blocked for sole owners until ownership transfers. Team deletion lists the resources to be removed, and requires a typed confirm. Add a registration toggle: when off, invitations still work and the first admin can still register. Add force-password-reset: on next login, the user can do nothing else until they change it. `create_user_with_credentials` on `implementation` (P00.S07) covers the admin-created user once registration is off. Done, 2026-12-12: `cargo test -p oxploy-api account_lifecycle_` green (4 tests) on real Postgres covering sole-owner refusal + transfer + deletion purge, registration toggle with invite/admin-credential paths, force-password-reset gating, and org delete preview/typed-confirm cleanup.
- **Acceptance:** A sole owner cannot delete their account. Deletion removes sessions and tokens. Disabled registration returns 403, and invites still succeed.
- **Verify:** `cargo test -p oxploy-api account_lifecycle_`
- **Size:** M


### P14.S04 — Token scopes and limits
- **Features:** IAM-012, IAM-013, IAM-029
- **Depends on:** P14.S01, P13.S01
- **Refs:** `ref/coolify/app/Jobs/ApiTokenExpirationWarningJob.php`, `ref/coolify/app/Models/PersonalAccessToken.php`
- **Do:** Add scopes per token: `read`, `read:sensitive`, `write`, `deploy`, `root`. Existing tokens get `root` and a warning. A token never exceeds its owner's rights. Mask secrets in responses without `read:sensitive`. Warn 7 days before expiry. Enforce the IP allow-list for API tokens, with a recovery path through the CLI. Done, 2026-12-12: `cargo test -p oxploy-api token_scopes_` green (3 tests) on real Postgres: read/deploy scope guards, secret masking boundaries, owner ceiling + legacy root warning, at-most-once expiry warning, IP allow-list deny + clear recovery.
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
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first on a fresh database: that `POST /auth/register` and `POST /admin/setup` get `403` without the token printed at boot, then with it the first administrator owns the Default Organization, and that the E2E harness, which now runs `oxploy setup-token` before its first-admin setup request, still creates its admin.
### P14.S12 — The trusted origins are checked
- **Features:** IAM-040
- **Depends on:** P14.S11
- **Do:** Decide what the trusted origins guard, keep the list once for the instance instead of on the row of one administrator, and hold that request to the list, with a test on each side of the line. No new dependencies.
- **Acceptance:** A call from an origin outside the list is refused, and the addresses of the panel itself still pass.
- **Verify:** `cargo test -p oxploy-api trusted_origins_`
- **Size:** S
- **Implemented:** 2026-12-10. Verification is deferred to the final pass (D-21). The test on each side of the line is not written yet, so check first that a `POST` with `Origin: https://evil.example` gets `403` while the same `POST` with the panel's own address or with no `Origin` passes, that `POST /sso/{id}/acs` from the origin of the identity provider and a same-origin WebSocket still pass while a WebSocket from another origin is refused, and that the migration drops `user."trustedOrigins"` on a database that still has the column.
