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
