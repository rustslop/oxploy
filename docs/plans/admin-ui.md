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

---

## Round 2 addendum — component-depth audit (35 findings, grouped)

Round-1 pass was page-level; this addendum covers in-page features (dialogs, per-row
actions, detail tabs). Backend halves live in the referenced sub-plans; all UI tasks ship
the visual-parity gate.

| # | Pri | Task | Upstream ref | Backend dep |
|---|-----|------|--------------|-------------|
| 13 | P1 | Service-detail tabs: Schedules + Patches tabs on application & compose; Monitoring tab (per-service charts) on app/compose/DB; DB Logs tab (since/search); DB Advanced tab (image/command/args, volumes, networks, cluster, resources, rebuild) | `services/application/[id].tsx`, `compose/[id].tsx`, `postgres/[id].tsx`, `show-database-advanced-settings.tsx` | apps-builds #8, proxy-domains #12, servers-monitoring #4, databases-backups #7/#8 |
| 14 | P1 | Application advanced dialogs: 11 swarm/cluster setting forms, custom docker command + args editor, build-server + build-registry selectors, per-app Traefik config view/edit dialog | `application/advanced/cluster/swarm-forms/*`, `add-command.tsx`, `show-build-server.tsx`, `advanced/traefik/*` | apps-builds #1/#11, wiring-fixes #2 |
| 15 | P1 | Docker depth: container inspect/mounts/networks dialogs + copy-ID, remove-container confirm, file explorer + upload modal, log filters (line-count/since/status/search), AI analyze-logs dialog | `components/dashboard/docker/**` | servers-monitoring #9, proxy-domains #11 |
| 16 | P1 | Server ops: per-server SSH terminal modal, server-actions dialogs (reload Traefik, toggle dashboard, reload config, clean deployment queue), storage-cleanup dialog (unused images/volumes/containers/build-cache + cleanup schedule toggle), create-form fields (description, serverType, enableDockerCleanup) | `settings/servers/**` | servers-monitoring #3/#7, databases-backups #3 |
| 17 | P2 | Web Server ops: web-server/docker terminal modals, traefik logs modal, Traefik env editor, ports management (writable), auto-check-updates toggle, update server IP / web-server record, monitoring toggle (`metricsConfig.enabled`) + metrics-token display | `settings/web-server/*`, `web-server-settings.ts` metricsConfig | cli-install #4/#5, proxy-domains #1, servers-monitoring #4 |
| 18 | P2 | Access scoping UI: per-member permissions dialog (project/service/traefik/docker/scheduling switches + accessed servers/git-providers), invitations tab (list/resend/cancel) + change-role dialog, enforce-SSO + remote-servers-only toggles | `settings/users/*`, `settings/servers/actions/*` | auth-org #1/#4/#6, schema-parity C |
| 19 | P2 | Small dialogs batch: certificate upload dialog, git-provider edit + credential fields (4 providers), Networks management page (create/sync/assign), tag-manager bulk assignment, schedule run-manually action, AI test-connection + model list, registry test + edit, SSH-key generate, DB external-credentials panel + publish-external-port UI | `settings/**`, `components/dashboard/networks/*`, `postgres/general/show-external-*` | proxy-domains #4/#8/#10/#12/#13, notifications-git #8, databases-backups #6, schema-parity A/B |
