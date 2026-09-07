# Sub-plan: Applications & Builds coverage

> Coverage-audit round 1 (2026-09-07), auditor area 1. Master plan: `docs/master-plan.md` §11.
> Upstream ref: `/Users/hmziq/os/deploy/dokploy` — `packages/server/src/utils/builders/`, `services/{application,deployment,patch,patch-repo,preview-deployment}.ts`.

## Goal

Application deploy produces the same Swarm service upstream would, with full build options, working preview deploys, and CI-triggerable deploys.

## Current state (verified)

CRUD, provider saves, deployment listing/kill/logs, rollbacks, patch CRUD are complete. But the deployed Swarm service ignores mounts/ports/networks, preview deploys spawn nginx:alpine, Dockerfile/Nixpacks builders drop most build options, and watch-path filtering has zero call sites.

## Tasks

| # | Pri | Task | Upstream ref | Acceptance |
|---|-----|------|--------------|------------|
| 1 | P0 | Swarm service spec: mounts (volume/bind/file-with-content), `EndpointSpec` published ports, service networks from `mechanizeDockerContainer` | `utils/builders/index.ts` | Deployed app with mount+port+network matches upstream spec fields; port/mount/redirect e2e test |
| 2 | P0 | Preview deploy: build the PR branch (real build pipeline), preview env/secrets, HTTPS preview domain, teardown | `services/application.ts` `deployPreviewApplication` | PR preview serves the built app at generated subdomain |
| 3 | P0 | Wire `watch_paths::should_deploy` into all 4 webhook handlers + deploy-by-token | `pages/api/deploy/github.ts:254` | Non-matching push does not deploy (test) |
| 4 | P0 | `save_environment` persists buildArgs, buildSecrets, createEnvFile; add update path for all build fields | `routers/application.ts:490` | API can set/read all builder inputs |
| 5 | P1 | Dockerfile builder: `--secret`, `--target`, `--no-cache`, dockerContextPath, env-file creation | `utils/builders/docker-file.ts` | Each option produces expected command (unit tests) |
| 6 | P1 | Nixpacks: `--env`, cleanCache, publishDirectory extract→static-nginx two-phase build; Static: `isStaticSpa` try_files config | `utils/builders/{nixpacks,static}.ts` | SPA deploy serves routes via nginx fallback |
| 7 | P1 | Deploy-by-token: public `POST /api/deploy/{refreshToken}` (+compose variant), watch-path aware | `pages/api/deploy/[refreshToken].ts` | curl with token triggers deploy |
| 8 | P1 | Patch-repo workflow: clone, list/read files, save-editor-file-as-patch, mark-for-deletion, cleanPatchRepos | `services/patch-repo.ts` | Patch created via editor applies on next deploy |
| 9 | P1 | Git submodules: `enableSubmodules` honored in clone | clone paths in `oxploy-infra::git` | Repo with submodules clones with them |
| 10 | P2 | Port update + mount update endpoints (edit without delete/recreate) | `routers/port.ts:87`, `mount.ts:138` | Update routes exist and re-apply |
| 11 | P2 | `buildServerId` targeting: build-type jobs execute on the configured build server | `services/patch-repo.ts:26`, A4 dependency | Build job runs remotely when set |
| 12 | P2 | Nginx quickstart one-click (hello-world + traefik.me + auto-deploy) | `routers/application.ts:144` | Endpoint deploys working demo |
| 13 | P2 | Image ops: remove-image + get-image-config routes; build-cache listing endpoint | `routers/docker-image.ts`, `docker-disk-usage.ts` (new upstream 2026-08) | Routes match upstream surface |

## Verification gate

`just check` + `just test` green; deploy e2e (app with mount+port+domain) on dind testcontainer; upstream-diff review of generated swarm spec.
