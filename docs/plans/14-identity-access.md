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
| IAM-008 | Permission checks on routes | DC | 🟡 | Reopened 2026-12-24: several handlers check the role only, see IAM-046, DBS-053 and BAK-033. Implemented in `b448d126b`, not yet verified on a clean install. Tests: `a_service_named_like_a_container_does_not_open_it`, `another_organization_reaches_no_resource_by_id`. Earlier evidence: `rbac_route_table_anonymous_gets_are_refused` + `rbac_scoped_member_matrix_and_cross_org_404` in `core/crates/oxploy-api/tests/identity_p14_tests.rs`: every OpenAPI GET refuses anonymous callers except the checked-in public allow-list, and owner/admin/member/scoped-member reads are matrix-tested on real Postgres (2026-12-12). | P14.S14 |
| IAM-009 | Resource-level member access | D | 🟡 | Reopened 2026-12-24: resource scope is not applied to several routes, see IAM-046, DBS-053 and AIX-012. Implemented in `a95819c0b`, not yet verified on a clean install. Tests: `another_organization_reaches_no_resource_by_id`, `another_tenants_ids_are_not_found_on_any_route`. Earlier evidence: Same matrix test: a scoped member sees only its project/environment (`GET /projects` filtered), cross-org and out-of-scope reads answer 404, and application deploy/stop/start lifecycle handlers now enforce `require_env_and_service_access` (they previously checked only the base permission) — `core/crates/oxploy-api/tests/identity_p14_tests.rs`, real Postgres 2026-12-12. | P14.S14 |
| IAM-010 | Custom roles | D | ✅ | `core/crates/oxploy-api/src/routers/custom_role.rs:243`; pending P00.S05 review | — |
| IAM-011 | API keys with expiry | DC | ✅ | `core/crates/oxploy-api/src/routers/api_key.rs:25`; hashed, constant-time check | — |
| IAM-012 | API token scopes | C | 🟡 | Reopened 2026-12-24: one Docker route returns values unmasked to a token without sensitive read (`core/crates/oxploy-api/src/routers/docker.rs:586`). Implemented in `b448d126b`, not yet verified on a clean install. Tests: `a_limited_key_can_be_saved_after_its_project_is_gone`, `container_lists_show_only_the_callers_own`. Earlier evidence: `token_scopes_read_deploy_masking_and_owner_ceiling` in `core/crates/oxploy-api/tests/identity_s04_tests.rs`: read token 403 on writes, deploy token deploys (202) but env reads 403, env values masked without `read:sensitive` and unmasked with it, member root token still refused admin/project-create (owner ceiling), legacy key shows scopes `[root]` + warning. Real Postgres, 2026-12-12. | P11.S19 |
| IAM-013 | Token expiry warning | C | ✅ | `token_scopes_expiry_warning_fires_once`: `POST /api-keys/check-expiry` warns a 30-day token expiring in 3 days once (atomic `expiration_warning_sent_at` claim) and the second sweep warns 0. Real Postgres, 2026-12-12. | — |
| IAM-014 | OAuth: GitHub and Google | DC | ✅ | `core/crates/oxploy-api/src/routers/auth.rs:863` | — |
| IAM-015 | OAuth: Azure, Authentik, Clerk, Zitadel, GitLab, Bitbucket, Discord, Infomaniak | C | ✅ | `oauth_all_ten_providers_sign_in_against_fake` in `core/crates/oxploy-api/tests/identity_s05_tests.rs`: all ten providers (incl. GitHub/Google from IAM-014) complete authorize->callback->session against a local fake provider; DB row stores `enc:` ciphertext with no plaintext secret; public provider list shows enabled ones. `oauth_unverified_email_does_not_link_to_existing_account`: unverified Google/GitHub emails answer 403 and link nothing. Real Postgres + fake HTTP, 2026-12-12. | — |
| IAM-016 | Generic OIDC SSO | DC | ✅ | `core/crates/oxploy-api/src/routers/sso.rs:244`; secrets encrypted | — |
| IAM-017 | SAML SSO | D | ✅ | `just e2e saml_keycloak` PASS 19/19 on GitHub CI run 49331870846->49421150821 (native Docker, 2026-12-14): real Keycloak container, realm/client/user via admin REST, SP-initiated sign-in to a panel session, replayed response refused, NameID-tampered assertion refused. Plus `saml_fake_tests` in `core/crates/oxploy-auth/tests` (signed response verifies; tampered `SignatureInvalid`; wrong audience `AudienceMismatch`) and `saml_wire_metadata_login_and_acs_refusals` on real Postgres. | — |
| IAM-018 | Enforce SSO | D | ✅ | `core/crates/oxploy-api/src/routers/sso.rs:577` | — |
| IAM-019 | Trusted origins | D | ✅ | `core/crates/oxploy-api/src/routers/sso.rs:647` | — |
| IAM-020 | SCIM provisioning | D | ✅ | `cargo test -p oxploy-api scim_` green on real Postgres (2026-12-12): existing conformance suites (`scim_api_tests`, `scim_conformance_tests`: envelope, filter, pagination, hashed tokens, groups-as-roles, deprovision ends sessions <30s, GET-after-delete 404) plus `identity_s07_tests.rs` additions — `PUT /Users/{id}` replaces `active` (disable persists after a fix to explicit column update; re-enable works; userName rename refused) and RFC 7644 §3.6 reads (repeated DELETE 404, list/groups exclusion, re-create reactivates as plain member). | — |
| IAM-021 | Passkeys | DC | ✅ | Browser proof: `admin/e2e/passkeys.spec.ts` registers and signs in with a CDP virtual authenticator (Playwright, CI browser job run 49361488334: passkeys PASS among 17 passed) after the harness set `--admin-url http://localhost:<port>` so the WebAuthn RP origin matches (an IP-literal RP ID is rejected by webauthn-rs). Wire half: `identity_s08_tests.rs` on real Postgres (toggle gating, public status, last-sign-in-method 409, removal with password) and `passkey_builder_tests.rs` (localhost-with-port RP builds and starts). | — |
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
| IAM-032 | User groups with permission assignment | K | ✅ | `rbac_matrix_groups_capabilities_and_removal_effect` in `core/crates/oxploy-api/tests/identity_s10_tests.rs`: `create_organization` seeds the `everyone` group (logs/inspect, no terminal), custom groups grant permissions/capabilities, and group-member removal holds on the next request. Real Postgres, 2026-12-12. | — |
| IAM-033 | Per-resource capabilities: logs, inspect, terminal, attach, processes | K | 🟡 | Reopened 2026-12-24: the same route and the explorers skip the capability check, see DCK-024. Implemented in `b448d126b`, not yet verified on a clean install. Tests: `a_service_named_like_a_container_does_not_open_it`, `terminal_execute_bounds_and_ends_the_command_in_a_container`. The terminal suite ran against a real Docker. Earlier evidence: Same test: without `server.attach` pointing an application at a server answers 403 naming the capability; granting it via a group opens the gate on the next request and revoking closes it; `GET /capabilities` returns the valid matrix. Real Postgres, 2026-12-12. | P11.S19 |
| IAM-034 | Service users with their own API keys | K | ✅ | `rbac_matrix_service_user_key_works_and_login_refused`: service user in a `project:read` group gets a working read key (200 on `/projects`, 403 on writes it was not granted) and `POST /auth/login` for it answers 401. Real Postgres, 2026-12-12. | — |
| IAM-035 | Step-up confirmation for destructive actions | PT | ✅ | `step_up_blocks_delete_until_password_confirmed` in `core/crates/oxploy-api/tests/identity_s11_tests.rs` on real Postgres: with the toggle on, DELETE without a grant answers 403, wrong password grants nothing, `POST /auth/step-up` + `x-oxploy-step-up` lets the delete through (project verified gone). E2E scenario `step_up` registered in `oxploy-e2e` (CI evidence to follow in the step report). | — |
| IAM-036 | CLI login through the browser | PT | ✅ | `cli_login_start_poll_approve_collect_once` on real Postgres: start -> pending poll -> browser approve -> key handed over once, second poll 400, deny path answers the poller 403; collected key authenticates. E2E scenario `cli_login` registered (CI evidence to follow). | — |
| IAM-037 | First-run setup token | P | ✅ | `setup_token_gates_first_admin_and_is_spent` on a fresh Postgres: register and `POST /admin/setup` without/with wrong token 403; with the issued token the first administrator owns the Default Organization, token row spent, second setup 409. The E2E harness proves the printed-token path on every run (`setup token is printed once`, `admin setup` PASS in `rbac_denied`, 2026-12-12); scenario `setup_token` registered for the refusal side. | — |
| IAM-038 | Audit middleware wired and recording | O | ✅ | Found by the P14.S02 wire test: the audit layer sat INSIDE `nest("/api/v1", …)`, which strips the prefix before an inner layer sees the request, so its `path.starts_with("/api/v1/")` check (`middleware/audit.rs`) never matched and the layer had recorded nothing since the cloud-gated days (nothing exercised it). Fixed by applying it to the outer router in `app()` (`core/crates/oxploy-api/src/lib.rs`), where full paths are visible. Proven by `audit_layer_records_mutations_in_the_default_build` in `core/crates/oxploy-api/tests/no_cloud_gate_tests.rs`: a POST through `app()` lands a `create`/`Organization` row in `audit_log` on real Postgres (red before the fix). Round-2 honesty re-audit (2026-11-19): that test re-ran green in the `no_cloud_gate_tests` run (5/5, shared real Postgres), and the layer still sits on the outer router in `app()` (`core/crates/oxploy-api/src/lib.rs:108-111`), applied after `.nest("/api/v1", …)` so full paths are visible | — |
| IAM-039 | The first admin is a member of an organization | D | ✅ | Matrix test: `create_organization` inserts the owner member row (`is_default`, role owner) seen in `GET /organizations/{id}/members` and `GET /organizations/mine` right after creation; S11 wire test proves the same for the first admin's Default Organization. Real Postgres, 2026-12-12. | — |
| IAM-040 | The trusted origins are stored and never checked | O | ✅ | `trusted_origins_refuses_evil_origin_and_passes_own` + `trusted_origins_schema_has_instance_list_not_user_column` in `core/crates/oxploy-api/tests/identity_s12_tests.rs` through `oxploy_api::app`: evil-origin POST 403, panel-origin and origin-less pass, GET and SAML ACS not held, instance list settable by admins only, schema has `web_server_settings.trusted_origins` and no `user."trustedOrigins"`. Real Postgres, 2026-12-12. | — |
| IAM-041 | Audit log with outcome, IP, auth method and changes | D | 🟡 | Implemented in `a2a34eec4`, not yet verified on a clean install. Tests: `success_denied_and_failed_changes_are_recorded_without_secrets`, `a_failed_sign_in_is_recorded`. | P14.S15 |
| IAM-042 | Require a second factor for everybody or admins | T | 🟡 | Implemented in `01990b6dd`, not yet verified on a clean install. Tests: `a_required_second_factor_leaves_only_enrolment`, `a_second_factor_holds_for_sso_and_needs_the_first_factor`. The SAML and social paths and the admins-only mode have no test. | P14.S17 |
| IAM-043 | SSO identity binding, and admin sign-out everywhere | T | 🟡 | Implemented in `f8341fd48`, not yet verified on a clean install. Tests: `an_administrator_signs_a_user_out_and_unlinks_them`, `oidc_links_an_existing_account_only_by_the_rules`, `accounts_from_before_links_keep_their_single_sign_on`. SAML linking has no test. | P14.S13 |
| IAM-044 | API keys limited to projects and services | D | 🟡 | Implemented in `86d56da3c`, not yet verified on a clean install. Tests: `core/crates/oxploy-api/tests/key_limit_tests.rs`. | P14.S18 |
| IAM-045 | SSO sign-in cannot take over an existing account | O | 🟡 | Implemented in `f8341fd48`, not yet verified on a clean install. Tests: `oidc_links_an_existing_account_only_by_the_rules`, `sso_providers_stay_inside_their_organization`, `an_organization_does_not_take_over_an_account_from_before_links`. | P14.S13 |
| IAM-046 | Create, duplicate and update routes check the organization and resource scope | O | 🟡 | Implemented in `a95819c0b`, not yet verified on a clean install. Tests: `another_organization_reaches_no_resource_by_id`, `nothing_is_created_in_or_moved_to_another_organization`, `cloud_accounts_and_scripts_stay_in_their_organization`. | P14.S14 |
| IAM-047 | The audit log is limited to the organization of the reader | O | 🟡 | Implemented in `ed2f6628f`, not yet verified on a clean install. Tests: `audit_entries_carry_and_show_only_their_organization`. | P14.S15 |
| IAM-048 | The recorded client IP comes from a trusted proxy only | O | 🟡 | Implemented in `f8341fd48`, not yet verified on a clean install. Tests: `forwarded_addresses_count_only_from_a_proxy`. | P14.S15 |
| IAM-049 | Social sign-in state is bound to the browser | O | 🟡 | Implemented in `f8341fd48`, not yet verified on a clean install. Tests: `oidc_state_works_only_in_the_browser_that_started_it`. | P14.S16 |
| IAM-050 | Password change attempts are rate limited | O | 🟡 | Implemented in `f8341fd48`, not yet verified on a clean install. Tests: `wrong_current_passwords_are_limited`. | P14.S16 |
| IAM-051 | Changing an email handles duplicates and letter case | O | 🟡 | Implemented in `01990b6dd`, not yet verified on a clean install. Tests: `emails_are_unique_without_regard_to_case`, `rows_that_already_collide_keep_working`. | P14.S16 |
| IAM-052 | Single sign-on from the sign-in page | O | ❌ | The sign-in page (`admin/src/lib/pages/auth/Login.svelte`) offers no provider, and a callback answers with JSON (`core/crates/oxploy-api/src/routers/sso.rs:594`) instead of opening the panel | P14.S19 |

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
- **Do:** Make the OAuth code table-driven and add the eight providers, storing per-provider settings encrypted. Link accounts only by verified email, to stop takeover through an unverified address. Done, 2026-12-12: `cargo test -p oxploy-api oauth_` green (2 tests) on real Postgres against a local fake OAuth provider for all ten providers, with encrypted-at-rest settings asserted and unverified-email linking refused.
- **Acceptance:** Each provider signs in against a fake endpoint. An unverified email from a provider does not link to an existing account.
- **Verify:** `cargo test -p oxploy-api oauth_`
- **Size:** M


### P14.S06 — SAML
- **Features:** IAM-017
- **Depends on:** P14.S01, P00.S05
- **Do:** Implement SP-initiated SAML 2.0 with a maintained library, or leave it behind OIDC if none is sound: review the options first. XML signature handling is a classic source of serious bugs, so signature wrapping and replay tests are required. Check a test identity provider such as Keycloak in E2E. Done, 2026-12-14: `just e2e saml_keycloak` PASS 19/19 on CI run 49421150821 (real Keycloak container; sign-in, replay and tamper refusals), with fake-IdP assertion tests in oxploy-auth and ACS refusal wire tests on Postgres.
- **Acceptance:** Sign-in works with Keycloak in E2E. Tampered assertions, wrong audience and replays are rejected.
- **Verify:** `just e2e saml_keycloak`
- **Size:** L



### P14.S07 — Finish SCIM
- **Features:** IAM-020
- **Depends on:** P14.S02
- **Do:** Implement SCIM 2.0 per RFC 7643 and RFC 7644: Users with filter and pagination, plus Groups mapped to roles. Provider tokens are hashed. Deprovisioning disables the user and ends their sessions. Done, 2026-12-12: `cargo test -p oxploy-api scim_` green on real Postgres incl. new PUT-active and deprovision-read/reactivation tests; the PUT persistence bug (ActiveModel update dropped the ban columns) is fixed in `scim.rs`.
- **Acceptance:** A SCIM conformance run passes for the implemented resources. A deprovisioned user's session ends within 30 seconds.
- **Verify:** `cargo test -p oxploy-api scim_`
- **Size:** M


### P14.S08 — Passkeys
- **Features:** IAM-021
- **Depends on:** P14.S01
- **Refs:** `ref/coolify/app/Livewire/Profile/Passkeys.php`
- **Do:** Use the `webauthn-rs` crate for register, sign in, list, rename and remove. Add an instance toggle. A user cannot remove their last sign-in method. Done, 2026-12-14: wire tests green on real Postgres (`identity_s08_tests`, `passkey_builder_tests`); Playwright virtual-authenticator spec passes in CI run 49361488334 (register + sign-in + list), with the harness --admin-url localhost fix that the RP-ID rejection required.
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
- **Do:** Add groups, including an everyone group, that hold permissions. Add capability flags per resource, so a user can read logs without getting a terminal. Add non-login service users with their own keys. Design from Komodo's docs only, because its code is GPL. Done, 2026-12-12: `cargo test -p oxploy-api rbac_matrix` green (2 tests) on real Postgres: everyone-group seeding, capability grant/removal immediacy via the attach gate, and service-user key works + login refused.
- **Acceptance:** A matrix test covers each capability for each resource type. A service user's key works and it cannot log in. Removing a user from a group takes effect on the next request.
- **Verify:** `cargo test -p oxploy-api rbac_matrix`
- **Size:** L


### P14.S11 — Stronger authentication
- **Features:** IAM-035, IAM-036, IAM-037
- **Depends on:** P14.S01
- **Do:** Generate a setup token at install, print it once, and require it for the first admin, so nobody else can claim a fresh panel. Add an optional password or 2FA re-check on delete and on other destructive actions. Add a browser approval flow for the CLI. `is_first_run` and `create_admin_user` on `implementation` (P00.S07), with their five tests, are the precondition. Done, 2026-12-12: `identity_s11_tests` green (3 tests) on real Postgres for setup-token gating/spending, step-up grant flow, and CLI browser-approval hand-over; E2E scenarios `setup_token`, `step_up`, `cli_login` written and registered for the CI lane.
- **Acceptance:** Registering the first admin without the token gets `403`. A delete without the re-check gets `403` when the setting is on. A CLI login completes through a browser approval, and an unapproved session times out.
- **Verify:** `just e2e setup_token step_up cli_login`
- **Size:** M

### P14.S12 — The trusted origins are checked
- **Features:** IAM-040
- **Depends on:** P14.S11
- **Do:** Decide what the trusted origins guard, keep the list once for the instance instead of on the row of one administrator, and hold that request to the list, with a test on each side of the line. No new dependencies. Done, 2026-12-12: `cargo test -p oxploy-api trusted_origins_` green (2 tests) on real Postgres through the outer app router, both sides of the line plus the migration schema state.
- **Acceptance:** A call from an origin outside the list is refused, and the addresses of the panel itself still pass.
- **Verify:** `cargo test -p oxploy-api trusted_origins_`
- **Size:** S

### P14.S13 — SSO identity binding and session control
- **Features:** IAM-043, IAM-045
- **Depends on:** —
- **Do:** Bind an SSO identity to provider and subject, link an existing account only with a verified email in the provider domain and never by email alone for privileged accounts, and tie provider create and edit to the organization of the caller. Add sign-out everywhere and reset of the SSO link for administrators.
- **Acceptance:** Tests against a fake provider show that an unbound identity cannot reach an existing account and that sign-out ends every session.
- **Verify:** `cargo test -p oxploy-api sso`
- **Size:** M
- **Implemented:** 2026-12-25 (`f8341fd48`). Verification is deferred to the final pass (D-21).

### P14.S14 — Scope check on every route
- **Features:** IAM-008, IAM-009, IAM-046
- **Depends on:** —
- **Do:** Audit every route that takes or lists an id and use the shared scope helpers. Extend the matrix test from reads to writes across organizations.
- **Acceptance:** The matrix covers writes and fails for a route without a scope check.
- **Verify:** `cargo test -p oxploy-api rbac`
- **Size:** L
- **Implemented:** 2026-12-25 (`b448d126b`, `a95819c0b`). Verification is deferred to the final pass (D-21).

### P14.S15 — Audit log that records outcome and context
- **Features:** IAM-041, IAM-047, IAM-048
- **Depends on:** —
- **Do:** Store organization, IP, user agent, auth method, outcome, resource name and a redacted change list. Record failed sign-ins and credential changes. Filter reads by organization and take the client IP only from a trusted proxy.
- **Acceptance:** A denied request reads as denied, and one organization sees none of the rows of another.
- **Verify:** `cargo test -p oxploy-api audit`
- **Size:** L
- **Implemented:** 2026-12-25 (`a2a34eec4`, `ed2f6628f`, `f8341fd48`). Verification is deferred to the final pass (D-21).

### P14.S16 — Account hardening
- **Features:** IAM-049, IAM-050, IAM-051
- **Depends on:** —
- **Do:** Tie the OAuth state to a cookie, put password change behind the auth rate limit, and normalise and check email addresses on change.
- **Acceptance:** Each case has a test through the API.
- **Verify:** `cargo test -p oxploy-api identity`
- **Size:** S
- **Implemented:** 2026-12-25 (`f8341fd48`, `01990b6dd`). Verification is deferred to the final pass (D-21).

### P14.S17 — Required second factor
- **Features:** IAM-042
- **Depends on:** P14.S13
- **Do:** Add an instance setting for everybody or administrators that covers password and single sign-on. It can be turned on only by an admin who has a factor, and the last factor cannot be removed while it is on.
- **Acceptance:** A user without a factor can only enrol one.
- **Verify:** `cargo test -p oxploy-api two_factor`
- **Size:** M
- **Implemented:** 2026-12-25 (`01990b6dd`). Verification is deferred to the final pass (D-21).

### P14.S18 — Resource limits on API keys
- **Features:** IAM-044
- **Depends on:** P14.S14
- **Do:** Let a key name projects and services. It only narrows its owner.
- **Acceptance:** A limited key gets 404 outside its list.
- **Verify:** `cargo test -p oxploy-api api_key`
- **Size:** M
- **Implemented:** 2026-12-25 (`86d56da3c`). Verification is deferred to the final pass (D-21).

### P14.S19 — Single sign-on from the sign-in page
- **Features:** IAM-052
- **Depends on:** —
- **Do:** List the enabled providers on the sign-in page without telling more than their names. After the callback, open the panel, or the sign-in page with the reason of a refusal.
- **Acceptance:** A user signs in through OIDC and through SAML in a browser without typing an address.
- **Verify:** `just e2e saml_keycloak` and a browser test of the sign-in page
- **Size:** M
