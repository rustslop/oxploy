# Sub-plan: Admin UI coverage

> Coverage-audit round 1 (2026-09-07), auditor area 8. Master plan: `docs/master-plan.md` §11.
> Upstream ref: `apps/dokploy/pages/dashboard/**`, `apps/dokploy/components/dashboard/**`. Every task here ships the visual-parity gate (CLAUDE.md).

## Goal

The admin SPA covers upstream's page surface: the consolidated Overview page, onboarding, the six missing settings sections, and full Docker/notification coverage. Detail pages (application/compose/database) are already substantially complete.

## Current state (verified)

35 API namespaces all consumed; application page has 15 tabs; settings mostly present. Missing: Overview page (upstream consolidated deployments/swarm/networks into it + docker tabs), onboarding wizard, vault/dns/sessions/deployments-concurrency/api-keys settings sections, web-domain panel + web-server backup UI, notification event toggles + 6 of 12 provider types in the form, impersonation banner.

## Tasks

| # | Pri | Task | Upstream ref | Acceptance |
|---|-----|------|--------------|------------|
| 1 | P1 | Overview page: services/backups/domains/deployments tabs + queue subtab (feeds: servers-monitoring plan #13, B6) | `pages/dashboard/overview.tsx` | Parity screenshots committed |
| 2 | P1 | Settings: Sessions (list/revoke devices), API keys (profile section), Deployments (builds-concurrency per server) | `settings/{sessions,profile,deployments}.tsx` | Three sections live against new backend routes |
| 3 | P1 | Settings: DNS providers + zone detail; Secrets (vault providers) — lands with proxy-domains plan #6/#9 | `settings/{dns,secrets}.tsx` | Provider CRUD UI against new routers |
| 4 | P1 | Notification form: event toggle flags + all 12 provider types (resend/mattermost/pushover/custom/lark/teams) | `schema/notification.ts`, notifications form | Create/edit persists flags; all 12 types configurable |
| 5 | P1 | Docker page: add Events, Disk Usage, Health, Swarm tabs | `pages/dashboard/docker.tsx:73-113` | Tabs live; events stream renders |
| 6 | P2 | Onboarding wizard on home (create server → project → first app; incl. nginx quickstart from apps-builds plan #12) | `components/dashboard/onboarding/*` | Wizard completes first deploy |
| 7 | P2 | Requests page upgrade: activation toggle, log-cleanup status, distribution chart, date-range | `components/dashboard/requests/show-requests.tsx` | Chart + toggles live |
| 8 | P2 | Traefik file manager: list/create/edit/delete dynamic configs, per-server filter | `pages/dashboard/traefik.tsx` | File CRUD against settings routes |
| 9 | P2 | Web Server page: web-domain panel (panel domain + letsencrypt) + web-server backup/restore UI | `settings/server.tsx` | Backup/restore round-trip from UI |
| 10 | P2 | Environment create flows: git-source selection at create, import-existing, duplicate project, AI-assisted create | `components/dashboard/project/add-*.tsx` | All four create paths reachable |
| 11 | P2 | Schedules server scoping (server vs dokploy-server types); impersonation banner; redirects management UI; swagger page | `schedules.tsx`, `components/dashboard/impersonation/`, `redirects.ts` | Each visible and wired |
| 12 | P3 | Fix Dashboard recent-deployments dead `onclick` (fold into C6 type-error sweep) | `Dashboard.svelte:189` | Rows navigate |

## Verification gate

Per CLAUDE.md UI-parity hard rule: every task ships `admin/__visual_parity__/{page}/` screenshots + delta report; `bun -C admin run check`/`lint` green.
