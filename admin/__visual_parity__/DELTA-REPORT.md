# Visual Parity — DELTA REPORT (z-workflow run 2, round 8)

Captured against the LIVE stack: Vite dev :5174 -> API :3000, real login
(admin@oxploy.local), seeded data (project `fixa`, apps r4/r5-nginx + r5-noimage,
composes r4-stack/vision-stack, postgres fixa-pg + 4 engine rows, 7 docker networks).
37/37 pages captured full-page at 1440x900 into `./{slug}/current.png`.
Per-page console/pageerror/HTTP>=400 counts: `./shot-report.json` — zero on all 37.
Upstream reference (READ-ONLY): /Users/hmziq/os/deploy/dokploy (pages router:
apps/dokploy/pages/dashboard/**).

| page | verdict vs upstream |
|---|---|
| dashboard | rendered cleanly — welcome + projects grid; dokploy equivalent pages/dashboard/home.tsx (same "home/projects first" structure) |
| overview | rendered cleanly — 4 stat cards (Services 11 / Running / Queued / Domains) + Services/Backups/Domains/Deployments tabs, statuses unquoted (`idle`/`running`/`error`); dokploy overview.tsx is web-server-orientated — oxploy reworked, intentional divergence |
| projects | rendered cleanly — card grid with env-aware navigation; dokploy projects.tsx (list+create) structurally similar |
| application-detail | rendered cleanly — header status badge `running`, Deploy/Reload/Rebuild/Actions, 17 tabs (General..Advanced); tab inventory matches dokploy application tabs concept; Source form per-provider sub-tabs (GitHub/GitLab/Bitbucket/Gitea/Git/Docker/Upload) vs dokploy's tabbed source form — similar; NOTE: "Save Docker Source" is a silent no-op (PUT /applications/{id}/source/docker does not exist server-side; see finding 9 in STATE round 8) |
| compose-detail | rendered cleanly — header badges unquoted (idle/github), file-editor + services layout; dokploy compose equivalent exists under project/[projectId]/environment/[environmentId]/compose |
| postgres-detail | rendered cleanly (was blank crash, finding 18) — header + PostgreSQL badge + General/Environment/Connection/Logs/Advanced/Backups tabs + Service Info (name, app name, docker image, status unquoted); cosmetic: name shown twice (header + subtitle); dokploy equivalent .../databases/postgres/[serviceId] |
| deployments | rendered cleanly — table NAME/APPLICATION/STATUS/STARTED/DURATION with colored done/error badges; matches dokploy deployments.tsx concept; STARTED/DURATION columns stay `-` (started_at null — backend never sets it; minor gap) |
| docker | rendered cleanly — real container list (oxploy-pg) with tabs; dokploy docker.tsx equivalent |
| monitoring | rendered cleanly — CPU/MEM/DISK/UPTIME stat cards with REAL host values + 4 Chart.js canvases + Container Stats; NO WS handshake errors (polls /api/v1/monitoring/host, finding 20); note: Container Stats shows perpetual skeleton rows when no per-container producer is streaming (honest, not a crash); dokploy monitoring.tsx uses WS per container |
| schedules | rendered cleanly — empty-state table; dokploy schedules.tsx equivalent |
| swarm | rendered cleanly — live node (orbstack manager) + service (oxploy-r5-nginx nginx:alpine) cards; amber info box verified separately when swarm inactive (evidence run2-verify/f21-swarm-amber.png); dokploy swarm.tsx concept |
| access-logs | rendered cleanly (was toFixed crash, finding 19) — summary line "0 requests · 0.0% success · 0 errors · avg 0ms" + search/status-filter/live toggle; empty state, no stat-card grid in empty state (cards appear only with data — verified zero-state renders, no crash); no direct dokploy page in this checkout |
| requests | rendered cleanly — empty state; dokploy requests.tsx equivalent |
| traefik | rendered cleanly — config editor layout; matches dokploy traefik.tsx concept (file-based config editing) |
| settings-server | rendered cleanly — Web Domain / Server Configuration / Features (Traefik Dashboard toggle persisted ON) / Web Server Backup / Traefik Environment Variables (file round-trip shows saved TRAEFIK_LOG_LEVEL=INFO) / Traefik Dynamic Configuration; declared residual: amber "Not yet persisted by the backend (handler is a no-op stub)" note still shown for Traefik Ports section (out of finding-16 scope per fixarea-E round 7); dokploy settings/server.tsx (dokploy/web-server) equivalent |
| settings-profile | rendered cleanly — profile form; dokploy profile.tsx equivalent |
| settings-servers | rendered cleanly — empty servers list; dokploy servers.tsx equivalent |
| settings-users | rendered cleanly — users table (admin row); dokploy users.tsx equivalent |
| settings-ssh-keys | rendered cleanly — generated key visible with copy/delete actions; dokploy ssh-keys.tsx equivalent |
| settings-ai | rendered cleanly — empty config form; dokploy ai.tsx equivalent |
| settings-tags | rendered cleanly — seeded tag chip visible; dokploy tags.tsx equivalent |
| settings-git-providers | rendered cleanly — empty provider list; dokploy git-providers.tsx equivalent |
| settings-registry | rendered cleanly — empty registry list; dokploy registry.tsx equivalent |
| settings-destinations | rendered cleanly — empty destinations; dokploy destinations.tsx equivalent |
| settings-certificates | rendered cleanly — empty certificates; dokploy certificates.tsx equivalent |
| settings-cluster | rendered cleanly — nodes list (live orbstack node post re-init); amber state verified when swarm inactive (run2-verify/f21-cluster-amber.png); no direct dokploy settings page (dokploy keeps swarm at dashboard level) — oxploy addition |
| settings-notifications | rendered cleanly — pushover provider channel card, badges unquoted; dokploy notifications.tsx equivalent (dokploy is per-provider tabs; oxploy card list — structural divergence) |
| settings-2fa | rendered cleanly — 2FA setup panel; dokploy has no dedicated 2fa page (lives in profile security) — oxploy divergence |
| settings-audit-logs | rendered cleanly — populated audit table (long page); dokploy audit-logs.tsx equivalent |
| settings-sessions | rendered cleanly — populated sessions table; dokploy sessions.tsx equivalent |
| settings-api-keys | rendered cleanly — empty api-keys list; no dokploy equivalent page in this checkout (profile-level in upstream) — oxploy divergence |
| settings-deployments | rendered cleanly — deploy settings; dokploy settings/deployments.tsx equivalent |
| settings-dns | rendered cleanly (was 500, finding 5) — provider list empty state, no error banner; dokploy dns.tsx equivalent |
| settings-secrets | rendered cleanly (was 500, finding 6) — vault providers empty state, no error banner; dokploy secrets.tsx equivalent |
| settings-networks | rendered cleanly (was stub empty list, finding 17) — 7 real docker networks with driver badges (overlay/host/bridge/null) + attachable flags + Resync/Sync/Create Network; dokploy keeps networks at pages/dashboard/networks.tsx — oxploy moved under settings (route divergence) |
| settings-redirects | rendered cleanly — empty redirects table; no dokploy equivalent in this checkout — oxploy addition |
| login | rendered cleanly, zero console noise (was ~10x 401 burst, finding 15) — split-panel Sign in; dokploy pages/index.tsx login equivalent; Set-Cookie is now __Host-oxploy_session (finding 25) |

## Cross-cutting observations (NEW divergences — for fixers/judges; NOT added to docs/ui-divergence.md per instructions)

1. api-404-masks-errors: unmatched /api/v1 routes return HTTP 200 with an HTML
   "Oxploy API is running" fallback page (server root fallback) instead of 404 —
   client bugs become silent no-ops (this is what makes finding 9's save button
   "succeed"). Server-side fix candidate: 404 JSON for /api/v1/* unknown paths.
2. FE/BE contract drift (same class as findings 1/9): SourceProviderForm git path
   PUTs /applications/{id}/source/git — no such server route (server: POST
   .../save-git-provider); database create form omits required `app_name` (422);
   FE Partial<Application> still sends fields PATCH drops (restart_policy,
   health_check_path, privileged, network_mode — judge fixarea-B info).
3. deployments table STARTED/DURATION always "-" (deployment.started_at never set).
4. Monitoring Container Stats renders permanent skeletons when no per-container
   stats stream exists (no producer endpoint; polling host stats only).
5. Sidebar fullPage-screenshot artifact: nav is an inner scroll container, so
   full-page captures clip the sidebar's lower items (Settings list cut after Git
   Providers) — cosmetic capture artifact only, not a page defect.

---

# Visual Parity — DELTA REPORT addendum (z-workflow run 6, F4 ui-fixes)

Captured against the LIVE stack: Vite :5173 → API :3000 (not restarted), real
login (admin@oxploy.local). Pages touched by F4 re-captured at 1280x600 into
`./{slug}/fix6-f4-*.png`; full evidence narrative:
`.z-workflow/audit-run4/fix6-f4-live-verification.txt`. Console on every
visited page: zero page errors, zero console output besides [vite] debug lines.

| page | screenshot | F4 delta |
|---|---|---|
| settings-registry | fix6-f4-registry.png | create-dialog sends a defaulted registry_url per type (dockerhub → https://index.docker.io/v1/, J-27); failure toast added; empty list after throwaway cleanup — layout unchanged vs upstream registry.tsx |
| settings-server | fix6-f4-webserver.png | unchanged behavior re-verified: amber "Traefik is not installed on this host" empty-state on Traefik-less hosts (J-35 VERIFIED, pre-existing commit 18c15ae) |
| monitoring | fix6-f4-monitoring.png, fix6-f4-monitoring-charts.png | charts re-rendered by local LineChart wrapper (J-36): all 4 canvases painted, zero state_snapshot_uncloneable warnings across 3+ poll cycles; visual output identical to svelte-chartjs (same Chart.js construction: same colors/fills/legend/axes) |
| dashboard | fix6-f4-404.png | unknown routes now render the 404 page inside dashboard chrome (J-53), title "Page Not Found — Oxploy" |
| dashboard (titles) | — | tab title per page via DashboardLayout effect (J-54): "Home/Overview/Projects/Tags/Users/Monitoring/Registry/Web Server — Oxploy" |
| projects | fix6-f4-oq3-dropdown-open.png | OQ3 re-verification: card dropdown OPENS (Duplicate/Update/Delete) — run-5 "unopenable" was the compositor-freeze artifact; no code change |
| docker | fix6-f4-docker.png | log-pane action buttons now use components/ui/button with zinc-palette overrides (J-60) — visual parity preserved |
| traefik | fix6-f4-traefik.png | dynamic-config file rows now ghost Buttons (J-60) — visual parity preserved |

J-60 conversions without dedicated screenshots (dark overlays/dialog-only
buttons, DOM-verified): Terminal, DeploymentLogs, DashboardLayout drawer,
Tags, Users (Revoke), Servers (close terminal), ComposeDetail (Run/Delete),
Login (Lost access → link variant).
