# UI divergences from dokploy upstream

Every entry here is a deliberate divergence from 1:1 visual parity, per CLAUDE.md.
All other UI is copied Tailwind-class-for-class from `dokploy/apps/dokploy/`.

## admin-ui round 27 (2026-09-07)

1. **API Keys — settings page instead of a Profile tab.** Upstream places API
   keys in the profile page's tab set; oxploy ships a standalone
   `/dashboard/settings/api-keys` page in the house settings idiom. Same
   create/reveal-once/copy flow, different navigation entry point.
2. **Deployments (builds concurrency) — inputs cannot prefill current values.**
   The backend exposes no GET for the current global/per-server
   `buildsConcurrency` (only the PATCH response returns it), so inputs default
   to 1 and display the server-confirmed value after each save. Upstream
   prefills from `settings.getWebServerSettings` / `server.one`.
3. **Notifications edit-events dialog cannot prefill current flags.** The
   backend `GET /notifications` response omits per-event flag state, so the
   Edit Events dialog opens with the (unknown) defaults and PATCHes the
   user-visible toggles. Upstream prefills from the notification row.
4. **Overview — consolidated page shipped as a simplified port.** Four tabs
   (Services/Backups/Domains/Deployments) + running/queued/total stat cards
   exist, but the upstream 550-line services table (pagination, sort dropdown,
   per-row actions, links into service detail) is ported as a searchable merged
   table without pagination/sort/actions; list payloads lack the
   project/environment ids needed for detail deep-links. Queue subtab is a
   stat row instead of a nested subtab.
5. **Dashboard recent-deployments rows navigate to `/dashboard/deployments`**
   rather than the per-application deployment log; the deployment list payload
   lacks project/environment ids for a detail deep-link (upstream links via
   server-side joined ids).
6. **Notification event labels renamed for oxploy branding** — "Dokploy
   Backup"/"Dokploy Restart" render as "Oxploy Backup"/"Server Restart".
