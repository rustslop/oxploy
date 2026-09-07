# Sub-plan: Notifications & Git Providers coverage

> Coverage-audit round 1 (2026-09-07), auditor area 6. Master plan: `docs/master-plan.md` §11.
> Upstream ref: `packages/server/src/utils/notifications/*.ts`, `pages/api/deploy/*.ts` (public webhook receivers), `utils/providers/*.ts`.

## Goal

The notification library actually fires on real events, and git webhook receivers work publicly with signature verification — today both are unwired/unusable.

## Current state (verified)

All 12 channels have CRUD + test handlers; all 8 event flags stored; email templates exist. **But event→channel dispatch is called from exactly one place (server-threshold alerts) — deploy/backup/cleanup/restore jobs never send notifications.** The 4 git webhook handlers require an authenticated user (git servers can't authenticate), skip signature verification, and ignore watch-paths/skip-ci/ping. GitHub repo listing is missing (the only provider without it), and the GitHub App private-key flow is a stub.

## Tasks

| # | Pri | Task | Upstream ref | Acceptance |
|---|-----|------|--------------|------------|
| 1 | P0 | Event dispatch wiring: fan-out service invoked from deploy success/failure, backup, volume-backup, docker-cleanup, server-backup/restart jobs, honoring per-event channel flags; ServerThreshold email template added | `utils/notifications/{build-success,build-error,database-backup,volume-backup,dokploy-backup,dokploy-restart,docker-cleanup}.ts` | Failed deploy notifies subscribed channels (e2e with mock server) |
| 2 | P0 | Public webhook receivers: no AuthUser, HMAC signature verified at route (provider secrets), raw-body parsing, ping handling, `[skip ci]` + registry_package handling, per-app refreshToken token path | `pages/api/deploy/{github,[refreshToken]}.ts` | Unsigned request rejected; signed push deploys; skip-ci honored |
| 3 | P0 | Watch-paths + commit gating in webhook flow (wire `should_deploy`) | `utils/watch-paths/should-deploy.ts` | Non-matching push skipped |
| 4 | P1 | GitHub repo listing (`list_repositories` — parity with other 3 providers) | `utils/providers/github.ts:240` | Repos + branches listed in UI |
| 5 | P1 | GitHub App flow: JWT→installation token exchange, installation resolution in webhook, credential persistence | `utils/providers/github.ts:74,:95` | App-installed repo deploys without PAT |
| 6 | P1 | Preview deploys from pull_request webhooks + PR status comments (+security-blocked comment variant) | `services/github.ts` createPreviewDeploymentComment | PR opens → preview builds → comment posted |
| 7 | P2 | Mattermost/Lark/Teams native payload formats (channel/username, msg_type, card+facts) | `utils/notifications/utils.ts` | Native-format messages received (mock) |
| 8 | P2 | Create-time event flags on channels; provider sharing toggle + secret masking + accessibility scoping | `services/notification.ts`, `git-provider.ts:87` | Flags persist on create; masked reads |
| 9 | P2 | Bitbucket apiToken/OAuth flow (appPassword deprecated upstream) | `git-provider.ts:73`, bitbucket provider | apiToken auth works |
| 10 | P2 | test-all endpoint (absorbs B17) + notification threshold receiver (absorbs B9) | `notification.ts:492` receiveNotification | Both endpoints live |

## Verification gate

`just check`/`just test` green; wiremock tests: signature verify, skip-ci, event fan-out with per-event flags; PR-preview e2e on dind.
