# Sub-plan: Compose & Templates coverage

> Coverage-audit round 1 (2026-09-07), auditor area 2. Master plan: `docs/master-plan.md` §11.
> Upstream ref: `packages/server/src/utils/builders/compose.ts` (the spec for the deploy path), `services/compose.ts`, `templates/{github,processors,index}.ts`.

## Goal

Compose deploys behave like upstream: git sources, env files, domain labels, custom commands, isolation, cleanup — plus the template registry (absorbs plan rows B2/B3).

## Current state (verified)

All 31 compose procedures exist as endpoints, and the template processing engine (helpers + two-pass resolution) is 1:1. But `run_compose_deploy` is raw-YAML-only: no git clone, no env file, no domain labels, no custom command, no isolation networking, no fresh-volumes; delete leaves orphans; stop is destructive.

## Tasks

| # | Pri | Task | Upstream ref | Acceptance |
|---|-----|------|--------------|------------|
| 1 | P0 | Compose from Git source: provider clone, composePath, submodules, patches applied to compose; persist source_type on create/update | `services/compose.ts` `deployCompose` source branch | Git-sourced compose deploys from repo |
| 2 | P0 | Domain injection: Traefik labels written into compose at deploy/preview; `getConvertedCompose` returns merged file | `utils/docker/domain.ts` `writeDomainsToCompose` | Deployed compose routes domain via Traefik |
| 3 | P0 | Delete cleanup: down/remove (optional `--volumes`), rm compose dir, network disconnect, deployment cleanup | `services/compose.ts` `removeCompose` | No orphan containers/volumes after delete |
| 4 | P1 | createEnvFile: write .env (APP_NAME, COMPOSE_PROJECT_NAME, resolved envs), `--env-file`, export-env | builders/compose.ts `getCreateEnvFileCommand` | .env present in compose dir; vars resolvable |
| 5 | P1 | Custom deploy command + `sanitizeCommand` (shell-metachar guard ships with the feature) | builders/compose.ts `createCommand` | Custom command honored; injection attempt rejected |
| 6 | P1 | Isolated deployments: attachable network create + traefik connect; consume template `isolated` opt-out | builders/compose.ts; CompleteTemplate.config.isolated | Isolated compose reachable only via its network |
| 7 | P1 | Stop semantics: `docker compose stop` (keep containers) vs start `up -d` from stored files; not down/redeploy | `services/compose.ts` `stopCompose` | Stop preserves containers; start revives them |
| 8 | P1 | Fresh-volumes deploy option (`down --volumes` before up) | commit 36ba9fcb3 | Option flag honored |
| 9 | P1 | Template registry (absorbs B2/B3): remote registry fetch (meta.json + blueprints), tags, logo→icon field, deployTemplate persisting domain+mount records, processTemplate full wire shape, previewTemplate with CompleteTemplate, import on existing compose | `packages/server/src/templates/github.ts`, compose.ts template ops | Templates list from registry; deploy creates domains/mounts/icon |
| 10 | P2 | AI compose: suggest deployment variants from prompt + deploy suggestion | `routers/ai.ts` `suggest`/`deploy` | Prompt yields deployable variant |
| 11 | P2 | Compose git-fields update path (githubId/owner/branch/autoDeploy/triggerType/watchPaths) | compose.ts `update` | API persists all source fields |

## Verification gate

`just check`/`just test` green; compose e2e on dind: git-sourced compose with domain + env file + custom command; delete leaves zero docker artifacts.
