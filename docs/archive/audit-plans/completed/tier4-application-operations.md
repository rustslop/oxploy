# Tier 4 - Application Operations (21 missing)

## Item #29 from docs/audit.md

Dokploy has 31 application operations; Oxploy has 10. This plan adds the 21 missing ones.

## Current State
- application.rs: 11 handlers (list, create, get, update, delete, deploy, stop, start, redeploy, reload, save_environment)
- Routes mounted at /applications/* in mod.rs
- Entity has 87 fields including all provider-specific fields

## Implementation Plan

### Group A: Provider Save Endpoints (8 endpoints)
Each sets source_type + provider-specific fields, resets app status to Idle.

1. `save_build_type` - POST /applications/{id}/save-build-type
2. `save_github_provider` - POST /applications/{id}/save-github-provider
3. `save_gitlab_provider` - POST /applications/{id}/save-gitlab-provider
4. `save_bitbucket_provider` - POST /applications/{id}/save-bitbucket-provider
5. `save_gitea_provider` - POST /applications/{id}/save-gitea-provider
6. `save_docker_provider` - POST /applications/{id}/save-docker-provider
7. `save_git_provider` - POST /applications/{id}/save-git-provider
8. `disconnect_git_provider` - POST /applications/{id}/disconnect-git-provider

### Group B: Deploy Lifecycle (5 endpoints)
9. `mark_running` - POST /applications/{id}/mark-running
10. `cancel_deployment` - POST /applications/{id}/cancel-deployment
11. `clean_queues` - POST /applications/{id}/clean-queues
12. `clear_deployments` - POST /applications/{id}/clear-deployments
13. `kill_build` - POST /applications/{id}/kill-build

### Group C: Config & Monitoring (5 endpoints)
14. `refresh_token` - POST /applications/{id}/refresh-token
15. `read_traefik_config` - GET /applications/{id}/traefik-config
16. `update_traefik_config` - PUT /applications/{id}/traefik-config
17. `read_app_monitoring` - GET /applications/{id}/monitoring
18. `drop_deployment` - POST /applications/{id}/drop-deployment

### Group D: Search & Utility (3 endpoints)
19. `search` - GET /applications/search
20. `read_logs` - GET /applications/{id}/logs
21. `move` - POST /applications/{id}/move

## Files to Change
- `core/crates/oxploy-api/src/routers/application.rs` - add 21 handlers
- `core/crates/oxploy-api/src/routers/mod.rs` - add 21 routes
- `core/crates/oxploy-infra/src/db/services/core.rs` - add search/move/clear helpers
