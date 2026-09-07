# UI divergences from dokploy upstream

Every entry here is a deliberate divergence from 1:1 visual parity, per CLAUDE.md.
All other UI is copied Tailwind-class-for-class from `dokploy/apps/dokploy/`.

## admin-ui round 27 (2026-09-07)

1. **API Keys — settings page instead of a Profile tab.** Upstream places API
   keys in the profile page's tab set; oxploy ships a standalone
   `/dashboard/settings/api-keys` page in the house settings idiom. Same
   create/reveal-once/copy flow, different navigation entry point.
2. **Overview — consolidated page shipped as a simplified port.** Four tabs
   (Services/Backups/Domains/Deployments) + running/queued/total stat cards
   exist, but the upstream 550-line services table (pagination, sort dropdown,
   per-row actions, links into service detail) is ported as a searchable merged
   table without pagination/sort/actions; list payloads lack the
   project/environment ids needed for detail deep-links. Queue subtab is a
   stat row instead of a nested subtab.
3. **Dashboard recent-deployments rows navigate to `/dashboard/deployments`**
   rather than the per-application deployment log; the deployment list payload
   lacks project/environment ids for a detail deep-link (upstream links via
   server-side joined ids).
4. **Notification event labels renamed for oxploy branding** — "Dokploy
   Backup"/"Dokploy Restart" render as "Oxploy Backup"/"Server Restart".

## admin-ui round 29 (fix) — replaces round-27 entries 5/6 (backend gaps closed)

5. **Sessions page** (`show-sessions.tsx` port): markup, card layout
   (`max-w-6xl mx-auto`), header, search input, status filter, table classes
   and columns are copied verbatim; the shadcn "green" badge variant is
   emulated with an outline badge + emerald classes (no `green` variant in the
   admin badge component). Omitted as framework-bound: TanStack Table column
   sorting (ArrowUpDown icons shown statically), pagination controls, and the
   owner-only per-user filter (upstream derives it from
   `api.user.all` + joined user fields the oxploy session payload lacks —
   sessions carry no user identity, only `impersonated_by`). "User" column
   renders "This account"/"Impersonated session" instead of upstream's
   first/last/email.
6. **DNS Providers page** (`show-dns-providers.tsx` port): card layout
   (`max-w-5xl mx-auto`), header, `<ul>` list rows and all list-item classes
   copied verbatim. Divergences: generic `Globe` lucide icon instead of
   per-brand provider SVGs (no brand-icon set in admin); zones open in a
   dialog instead of navigating to a per-provider detail route (no
   `/settings/dns/{id}` page exists); Test-connection action added (oxploy
   backend capability upstream's list lacks).
7. **Secrets Providers page** (`show-vault-providers.tsx` port): card layout,
   header (incl. the `${{vault.<name>.<secret>}}` code reference), nested
   `bg-sidebar p-1` rows with `p-3.5 bg-background border` inner cards,
   assignment/type badges and reference syntax copied verbatim. Divergences:
   generic `Vault` lucide icon instead of per-brand SVGs; the assignments
   badge reflects the raw assignments JSON length (no assignments editor UI
   yet); Secret-names + Test-connection actions added (oxploy backend
   capabilities upstream's page lacks); header "Add Provider" button is not
   permission-gated (admin has no permissions context for these resources).
8. **Deployments (concurrent builds)** — page now prefills from the round-28
   GETs and clamps 1–64 (backend garde range); divergence remaining: header
   uses the house heading markup rather than shadcn CardTitle/CardHeader
   primitives, and there is no cloud-mode hiding (self-hosted only).

## admin-ui round 30 batch A (2026-09-07)

9. **Networks page** (`show-networks.tsx` port): card layout, header, sync/
   resync actions, create dialog and shadcn-table classes copied verbatim.
   Divergences: no TanStack sort/pagination; inspect shows the raw Docker
   inspect JSON in a dialog instead of upstream's expanded IPAM config row;
   per-server network scope and assign-to-service flows omitted (backend
   networks are local-daemon only; no assign endpoints).
10. **Application Monitoring tab**: upstream renders TanStack-Charts sparkline
    charts per metric; oxploy renders the same stat cards (CPU/Memory/Network)
    from the identical `/applications/{id}/monitoring` sample feed plus a
    tabular sample list (chart.js is installed but no per-app chart component
    exists in admin; logged as divergence).
11. **Schedules tab** (application + compose detail): list/create/run/delete
    mirror the Schedules page idiom; upstream links schedules via server-side
    joins and renders a cron editor dialog — oxploy uses a plain cron text
    input and client-side `service_id` filtering (schedule list payload has no
    project/env context).
12. **DB Logs/Advanced tabs**: upstream `show-database-advanced-settings.tsx`
    is a dialog with per-engine fields; oxploy ships tab pages with the same
    field set (image/command/args/memory/description + rebuild). Since is a
    datetime-local input converted to a UNIX timestamp.
13. **Task 19 small dialogs**: AI models/test, registry test/edit, SSH-key
    generate, tag bulk-assign, certificate upload dialogs added in the house
    settings idiom (upstream equivalents use shadcn form primitives; oxploy's
    admin lacks formsnap wiring for these pages). Git-provider EDIT is absent:
    the backend has no PATCH /git-providers/{id} route.

## admin-ui round 31 batch B (2026-09-07)

14. **Docker page Events/Disk Usage/Health tabs**: rendered in the house
    tab/table idiom against the same `/docker/events`, `/settings/
    docker-disk-usage`, `/docker/health` endpoints upstream uses; upstream's
    Swarm tab (overview/nodes/containers subtabs) is NOT consolidated here —
    oxploy keeps the separate `/dashboard/swarm` page (framework-bound
    consolidation left as-is). Events show raw timeNano/type/action/actor
    columns instead of upstream's formatted event feed component.
15. **Docker depth (task 15)**: inspect dialog shows Mounts/Networks summary +
    full inspect JSON (upstream uses tabbed structured dialogs); the file
    explorer renders the exec `ls` stdout verbatim with per-entry open/delete
    plus upload (upstream has a tree browser); AI log analysis button on the
    container-log modal POSTs `/ai/analyze-logs` (upstream wires it per
    application logs). Log stream filters beyond tail/auto-scroll follow the
    existing WS modal.
16. **Traefik file manager (task 8)**: file list/editor/create dialog mirrors
    upstream `file-system/show-traefik-system.tsx` layout; divergences: file
    DELETE omitted (no backend route), no per-server filter (single
    self-hosted proxy), editor is a plain monospace textarea instead of
    upstream's Monaco-based CodeEditor.
