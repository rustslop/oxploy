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
    tabular sample list (a shared `LineChart` component exists since fix-run 6
    (J-36) but is wired only on the Monitoring page — the per-app tab still
    has no charts; logged as divergence).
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
    admin lacks formsnap wiring for these pages). Git-provider EDIT was absent
    at the time (no PATCH route then) — since superseded by entry 27, which
    ships the Edit dialog + PATCH /git-providers/{id}.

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

## admin-ui round 32 (2026-09-07)

17. **Traefik file manager static-file limitation** (judge r31): the backend
    `/settings/traefik-file` route ALWAYS resolves its path as
    `dynamic/{name}.yml` (writer.rs app_config_path appends `.yml`, strips
    separators), so the static `traefik.yml` cannot be viewed/edited through
    it (it would read/write `dynamic/traefik.yml.yml`). UI-side mitigation:
    the static config is edited via the real `/settings/traefik-config`
    route (GET + POST, mod.rs) instead;
    dynamic configs are addressed by bare NAME; the directory listing is
    informational only (directories and static files are not selectable).
    A path-aware backend route would restore upstream's single file-tree UX.
18. **Onboarding card (task 6)**: upstream ships a multi-step wizard
    component (server → project → app); oxploy renders a guided two-step
    card on the Dashboard (create first project, nginx quickstart on the
    first environment, skip/complete via /projects/onboarding/*).
19. **Requests page (task 7)**: activation toggle + log-cleanup cron card
    added; upstream's request distribution chart is omitted (no chart
    component in the admin stack for this page) and date-range filtering
    stays on the Access Logs page.
20. **Web Server page (tasks 9/17)**: web-domain panel (host, Let's Encrypt
    email, HTTPS toggle), Traefik ports editor, dashboard toggle, Traefik env
    KEY=value textarea editor, web-server backup/restore card. Divergences:
    ports render as a comma-separated input (upstream uses structured
    entrypoint editors); the env editor edits raw container env lines
    (upstream shows structured rows); monitoring toggle/metrics-token
    (upstream metricsConfig) omitted — no backend surface for the panel
    metrics token; terminal modals live on Servers/Docker pages instead.
21. **Servers page (task 16)**: SSH terminal modal + storage-cleanup dialog
    added; upstream's per-server reload-traefik/toggle-dashboard/
    clean-queue actions are web-server-scoped in oxploy's backend and live on
    the Web Server page; create-form description/serverType/enableDockerCleanup
    fields omitted (backend create route lacks them).
22. **Users page (task 18)**: enforce-SSO toggle + organization invitations
    (invite/revoke, invite URL copied to clipboard) added. Divergences: the
    per-member permissions dialog (canAccessTo* switches) and member
    role-change UI are omitted this round (routes exist; dialog not built);
    remote-servers-only toggle omitted (no dedicated route — folded into
    settings PATCH the UI doesn't expose). SUPERSEDED (judge r32 disclosure,
    resolved by run 6 verification): BOTH editors now persist — ports via
    entry 25 (`ports.env` + managed-proxy recreate), Traefik env via
    `write_traefik_env` writing `{data_dir}/traefik/traefik.env` (0600) with
    best-effort apply to the managed proxy container; the amber "not yet
    persisted" notices are gone — the only remaining notice is the honest
    503 empty-state when Traefik is not installed on the host.
23. **Redirects page (task 11)**: house-idiom settings page (create with app
    selector, regen-config, delete) against the real /redirects CRUD;
    upstream renders redirects inside application settings. Impersonation
    banner PUNTED: /users/me (UserResponse) exposes no impersonation flag
    (user.rs:23-32 — sessions carry impersonated_by, the me payload does
    not). Swagger: OpenAPI link added to Web Server (GET /settings/openapi).
    Schedules server-scoping: the r32 punt evidence was WRONG — the schedule
    entity DOES carry server_id (entities/schedule.rs:29; ScheduleType::Server
    flattens into service_id). CORRECTED r33: create-side scoping implemented
    (Schedules page type select gains a Server option targeting a server id);
    a dedicated per-server schedule browser remains unbuilt. Task 10 import-existing PUNTED (no backend route); AI-assisted
    create limited to the existing /compose/ai/* surface.

## run-3 fixarea-K (2026-09-07) — supersedes parts of entries 16/17/20/22/23

24. **Traefik file manager — DELETE + path-aware routes landed** (supersedes
    entry 16's "no backend route" and entry 17): `/settings/traefik-file` is
    now path-aware (bare name → `dynamic/{name}.yml`, dotted name → exact
    path, traversal-guarded) and supports DELETE (static `traefik.yml`
    refused). Remaining divergences: no per-server filter (single
    self-hosted proxy), editor stays a monospace textarea (no Monaco).
25. **Web Server ports editor is now REAL** (supersedes the entry-22 amber
    notice): `update_traefik_ports` persists to
    `{data_dir}/traefik/ports.env` (0600) and recreates the managed proxy
    container when present; the amber "no-op stub" notice was removed.
    Divergences kept: comma-separated input instead of structured
    entrypoint editors; metricsConfig/metrics-token panel still omitted
    (USER-DECISION DIV-20).
26. **Impersonation banner shipped** (closes entry 23's punt):
    `/users/me` now returns `is_impersonated` (session `impersonated_by`
    join) and DashboardLayout renders an amber banner. Upstream's
    "exit impersonation" button is not wired (no dedicated exit route —
    logout returns to the admin login as before).
27. **Git Providers page gains Edit** (dialog + PATCH /git-providers/{id}).
    URL column still renders "—" (no url column in the oxploy entity —
    provider credentials live in the per-type token stores).
28. **Application Resources tab**: Restart Policy / Health Check Path /
    Privileged Mode controls are now DISABLED with a "not yet supported"
    note — the backend has no columns for them and the FE no longer sends
    them on PATCH (previously they rendered as editable and silently
    dropped). Upstream parity returns when the columns land.

## run-6 fixarea-F3 (2026-09-12) — source upload + git-provider fields

29. **Zip / tar.gz source upload is NOT available** (fix-run 6, J-9): the
    backend has no source-upload route at all — the SPA html-fallback used
    to answer `POST /applications/{id}/source/upload` with 200 + text/html,
    which the FE then rendered as success. Per FE-adapts-to-BE the phantom
    call was removed and the Application Source "Upload" tab now renders an
    explicit "Source upload is not available" notice directing users to a
    Git provider / Git URL. Upstream parity returns when a BE upload route
    lands.
30. **Git Providers page — create dialog drops the URL field; URL column
    removed** (fix-run 6, J-6; supersedes entry 27's "URL column still
    renders —"): `CreateGitProviderRequest` carries only
    name/provider_type/organization_id/user_id — there is no provider-URL
    field (self-hosted URLs live in the per-type token stores configured
    via `/gitlab/access-token`, `/gitea/access-token`, …). The FE create
    dialog no longer renders a URL input (it silently never persisted) and
    the table's always-empty URL column is gone. The create dialog now
    surfaces a real error message on failure instead of failing silently
    with the dialog stuck open.
