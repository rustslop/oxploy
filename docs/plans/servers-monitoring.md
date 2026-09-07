# Sub-plan: Servers, Cluster, Docker, Settings & Monitoring coverage

> Coverage-audit round 1 (2026-09-07), auditor area 4. Master plan: `docs/master-plan.md` §11.
> Upstream ref: `packages/server/src/setup/{server-setup,server-validate,monitoring-setup}.ts`, `routers/{server,cluster,swarm,docker,docker-volume,network,overview,settings}.ts`, `apps/{schedules,monitoring,api}/`.

## Goal

Multi-server Oxploy actually works: full remote provisioning/validation, a real monitoring story for remote hosts, node management, and the docker/network/overview surfaces upstream exposes.

## Current state (verified)

Settings router is near-complete (strongest area). But provisioning installs Docker only (no rclone/Traefik/build-tools/OS matrix), server security returns hardcoded JSON, the monitoring-agent model is missing (remote host metrics have no data source), scheduled DB/volume backups never fire (see databases-backups plan #3), and the network router is absent entirely.

## Tasks

| # | Pri | Task | Upstream ref | Acceptance |
|---|-----|------|--------------|------------|
| 1 | P0 | Provisioning expansion: rclone, /etc/oxploy dirs, Traefik instance+middlewares, Nixpacks/Buildpacks/Railpack, git-lfs/jq/openssl, build-server variant, 16-distro OS matrix incl. snap-docker guard | `setup/server-setup.ts` | Fresh Ubuntu/Debian/Alma/Rocky VM provisions to working host |
| 2 | P0 | Server validation: the 10 remote checks (docker, rclone, swarm, builders, dirs, network, sudo, docker group) with real disk/mem reporting | `setup/server-validate.ts` | `/servers/{id}/prerequisites` returns real per-check status |
| 3 | P0 | Server security audit: ufw/ssh/fail2ban/unattended-upgrades/non-root-sudo via SSH | `serverAudit` | `/servers/{id}/security` returns real findings |
| 4 | P1 | Monitoring agent model: deploy agent service on remote servers (metrics config, docker.sock mounts, alert callback), fetch host time-series via agent HTTP API | `setup/monitoring-setup.ts`, `apps/monitoring/main.go` | Remote server shows real CPU/mem/disk/net charts |
| 5 | P1 | Server delete guard: block when active services exist; cleanup deployments | `server.ts` `haveActiveServices` | Delete with active services rejected |
| 6 | P1 | Builds concurrency per server + global (DB-backed, enforced in job layer) | `updateBuildsConcurrency` | Concurrency respected under parallel deploys |
| 7 | P1 | Cluster node mgmt: node list, drain+remove worker, add worker/manager via join tokens (remote-aware) | `routers/cluster.ts` | Join/remove node from UI flow works |
| 8 | P1 | Swarm inspection: node info, node apps, app infos, container stats | `routers/swarm.ts` | Endpoints return live data |
| 9 | P1 | Docker: events stream endpoint + server health; container file explorer (list/read/write/delete) | `docker.ts:341-453`, `:454` | Explorer edits a file in a running container |
| 10 | P1 | Volume tools: size, file explorer, config, remove (7 ops beyond list) | `routers/docker-volume.ts` | Volume ops match upstream surface |
| 11 | P2 | Build-cache listing + prune (disk-usage detail) | `routers/docker-disk-usage.ts` | Cache entries listed with size/inUse |
| 12 | P2 | Network router: DB-backed networks, import/sync/resync/recreate/remove per server | `routers/network.ts` (9 procedures) | Network created in UI exists in Docker and syncs |
| 13 | P2 | Overview aggregates: services+backups+domains+queue in one query set | `routers/overview.ts` | Feeds admin Overview page (see admin-ui plan) |
| 14 | P2 | Settings minors: getReleaseTag, cloud-ips (cloud-gated) | `settings.ts:581,:1096` | Endpoints exist |

## Verification gate

`just check`/`just test` green; dind e2e for cluster/swarm/volume ops; provisioning e2e against a scratch VM (manual, documented in plan file as it lands).
