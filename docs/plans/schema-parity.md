# Sub-plan: Schema parity (migrations)

> Coverage-audit round 2 (2026-09-07), schema auditor. Master plan: `docs/master-plan.md` §11.
> Upstream migrations 0166–0190 add ~12 features oxploy's schema (stops at migration 13) lacks.
> This plan is the data-layer foundation several round-1 plans depend on; migrations are
> append-only (conventions rule 10).

## Goal

Column-for-column parity with upstream's schema for every feature oxploy plans to ship, so feature work starts from the right tables.

## Missing tables (6)

| Table | Upstream ref | Gates |
|-------|--------------|-------|
| `network` (+ `network_driver` enum) | schema/network.ts; migrations 0175/0178/0186 | Managed Docker networks (servers-monitoring #12) |
| `dns_provider` (+ `DnsProviderType`: cloudflare, route53, porkbun, infomaniak) | dns-provider.ts; 0185 | Automated cert issuance (proxy-domains #6) |
| `vault_provider` (+ 7 provider types) | vault-provider.ts; 0181 | Secrets-manager integrations (proxy-domains #9) |
| `forward_auth_settings` | forward-auth.ts; 0170 | Per-domain auth proxy (auth-org #13, cloud) |
| `scim_provider` | scim.ts; 0173 | SCIM provisioning (auth-org #13, cloud) |
| `passkey` (WebAuthn credentials) | 0177 | Passkey login (auth-org #10) |

## Column drift (12 groups)

| Columns | Tables | Gates |
|---------|--------|-------|
| `network_ids[]`, `detach_dokploy_network` | application + 6 DB engines; `service_networks` jsonb on compose | Network attach (wiring-fixes #3, databases-backups #1) |
| `icon`, `create_env_file` | compose (application already has them) | Compose UI + env file (compose-templates #4) |
| `enabled`, `forward_auth_enabled` | domain | Domain toggle (proxy-domains #1), forward-auth hook |
| `include_encryption_key` | backup | Encrypted-backup restore (databases-backups #12) |
| `enforce_sso`, `remote_servers_only` | web_server_settings | SSO enforcement (auth-org #4), webhook restriction |
| `builds_concurrency` | server | Build slots (servers-monitoring #6) |
| `default_role` | organization | Invite default role (auth-org #1) |
| `github_url` | github | GitHub Enterprise endpoints (notifications-git #5) |
| `onboarding_completed_at` | user | Onboarding wizard (admin-ui #6) |
| `verified`, `failed_verification_count`, `locked_until` | two_factor (own shape) | 2FA persistence + brute-force lockout |
| `organization_id` scoping (+ `description`) | schedule | Org-wide schedules (proxy-domains #12 area) |
| `description` | libsql | Consistency with other DB entities |

## Tasks

| # | Task | Acceptance |
|---|------|------------|
| 1 | Migration batch A (feature-critical): `network` table + `network_ids`/`detach_dokploy_network`/`service_networks` columns | Entities compile; old rows migrate cleanly |
| 2 | Migration batch B: `dns_provider`, `vault_provider` tables + enums | Round-1 proxy-domains tasks unblocked |
| 3 | Migration batch C: drift columns (compose icon/env-file, domain enabled/forward-auth, backup encryption-key, enforce_sso/remote_servers_only, builds_concurrency, default_role, github_url, onboarding_completed_at, 2FA lockout, schedule org-scope, libsql description) | All entities expose new fields; API accepts where planned |
| 4 | Migration batch D (cloud-gated features): `forward_auth_settings`, `scim_provider`, `passkey` | Tables exist; feature code stays behind `cfg(feature = "cloud")` / auth-org #10 |
| 5 | Entities + SeaORM models for all new tables/columns; `sea-orm-cli migrate generate` per batch | `just mup`/`mdown` roundtrip clean |

## Verification gate

`just mup` + `just mdown` on a populated test DB; entity roundtrip tests; cross-check each migration against the upstream drizzle file it mirrors.
