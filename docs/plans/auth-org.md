# Sub-plan: Auth, Org & Access coverage

> Coverage-audit round 1 (2026-09-07), auditor area 5. Master plan: `docs/master-plan.md` §11.
> Upstream ref: `packages/server/src/lib/auth.ts` (better-auth config), `routers/{user,organization,admin}.ts`, `routers/proprietary/*`, `services/permission.ts`.

## Goal

Capability parity with upstream's better-auth setup: membership management, session management, social/passkey sign-in, and durable SSO — while keeping oxploy's custom auth stack.

## Current state (verified)

Password auth, 2FA, API keys, custom roles, audit-log CRUD, license/whitelabel basics are complete. But membership/session primitives were ported as schema only — the management endpoints were never built (invitations have zero routes; org delete/switch missing; no session list/revoke; member permission columns never written). SSO providers live in an in-memory store (lost on restart). Social OAuth and passkeys are absent.

## Tasks

| # | Pri | Task | Upstream ref | Acceptance |
|---|-----|------|--------------|------------|
| 1 | P0 | Org membership endpoints: inviteMember (email w/ token), list/remove invitations, accept-invitation (public, validates expiry/status/email), updateMemberRole, removeMember | `organization.ts`, auth.ts `x-dokploy-token` hook | Invite → accept → member appears with role |
| 2 | P0 | Org lifecycle: delete (guarded), setDefault, active-org switch (session carries activeOrganizationId), multi-org list | `organization.ts:230,:545,:592` | User switches org; scoping follows |
| 3 | P0 | SSO durability + flows: persist providers (DB), public login/callback, real token exchange, SSO-signup auto-join with default role | `sso.ts`, auth.ts `sso()` | SSO login creates session; providers survive restart |
| 4 | P0 | enforceSSO: block password/passkey/social sign-in when enabled — **self-hosted, not cloud-gated** | auth.ts:137-145 | Enabled flag locks out password login |
| 5 | P1 | Session management: list sessions (ip/ua/isCurrent), revoke single session; password change revokes other sessions | `user.ts:289,:321` | UI lists devices; revoke kills that session |
| 6 | P1 | Member permission assignment: write canAccessTo*/accessedServers/accessedGitProviders; resolver reads them | `user.ts:461`, `permission.ts` resolvePermissions | Resource-scoped member sees only allowed resources |
| 7 | P1 | Social OAuth sign-in (GitHub, Google) + account linking — reuse `oxploy-auth/src/oauth.rs` primitives | auth.ts `socialProviders` | OAuth sign-in creates/links account |
| 8 | P1 | Ban/deactivate user + impersonation endpoints (primitives exist) | better-auth `admin()` plugin | Banned user cannot log in; impersonation session flagged |
| 9 | P1 | Auth-event audit: login/logout/user-update emit audit rows | auth.ts session hooks | Audit log shows auth events |
| 10 | P2 | Passkeys/WebAuthn (scope decision needed — new authenticator surface) | auth.ts `passkey()` | Passkey register + sign-in |
| 11 | P2 | Template bookmarks endpoints (column exists) | `user.ts:811,:820` | Toggle + list bookmarks |
| 12 | P2 | Trusted origins management (host/serverIp defaults) | `sso.ts` getTrustedOrigins | Origins CRUD; CSRF/TRUSTED_ORIGINS consistent |
| 13 | P2 cloud | Enterprise: settings + default org role + seat limits; SCIM 2.0 (NEW upstream); forward-auth per-domain proxy; whitelabel reset + public config — all `cfg(feature = "cloud")` except where noted | `proprietary/{scim,forward-auth,license-key,whitelabeling}.ts` | Behind cloud feature; SCIM/forward-auth flagged NEW upstream (2026-06/07) |

## Verification gate

`just check`/`just test` green; `tests/rbac_matrix.rs` extended for member-scoped permissions; invite/accept and SSO login e2e.
