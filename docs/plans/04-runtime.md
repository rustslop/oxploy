# P04 — Runtime targets and container settings

**Depends on:** P00, P01, P02, P03

**Goal:** every setting a user saves actually reaches the running container, on Swarm and on plain Docker.

**Why:** the database stores CPU and memory limits plus 11 Swarm settings, and the deploy never reads them. Limits are built empty: `limits: Some(Limit { ..Default::default() })` at `core/crates/oxploy-jobs/src/deploy.rs:2037`. Coolify also runs on plain Docker with no Swarm, which Oxploy cannot do at all.

**Done means:** `app_limits_applied` passes, and the same scenarios pass on both runtime targets.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| RUN-001 | Swarm service deploy | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:1983`; live once the network exists, see [evidence](../status/evidence.md) | — |
| RUN-002 | Zero-downtime updates on Swarm | D | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:2005`; live, 40 of 40 requests succeeded during a redeploy | — |
| RUN-003 | Replicas | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:2047` | — |
| RUN-004 | Published ports | DC | ✅ | Endpoint spec from the port table: `core/crates/oxploy-jobs/src/deploy.rs:2054` | — |
| RUN-005 | Mounts: volume, bind, file | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:1645` | — |
| RUN-006 | Attach to chosen networks | DC | ✅ | Network attachments passed at `core/crates/oxploy-jobs/src/deploy.rs:1991` | — |
| RUN-007 | CPU and memory limits and reservations | DC | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: `parse_cpu_nano_cpus` and `parse_memory_bytes` (`core/crates/oxploy-domain/src/swarm.rs`) convert cores and megabytes/Docker units for `build_service_spec` (`core/crates/oxploy-jobs/src/deploy.rs`), with 422 validation on save in `update_application`. Not yet verified: that is the final pass (D-21). | P04.S01 |
| RUN-008 | Swap, swappiness, cpuset, CPU shares | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S06: added `limits_memory_swap`, `limits_memory_swappiness`, `limits_cpuset`, and `limits_cpu_shares` columns (`m20261203_000005_add_application_container_options.rs`), API validation/exposure in `application.rs`, Standalone `HostConfig` wiring in `deploy.rs`, and 422 rejection on Swarm servers. Not yet verified: that is the final pass (D-21). | P04.S06 |
| RUN-009 | Swarm health check | D | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: `health_check_swarm` is validated with 422 on save in `update_application` (`core/crates/oxploy-api/src/routers/application.rs`) and applied to `TaskSpecContainerSpec.health_check` in `build_service_spec` (`core/crates/oxploy-jobs/src/deploy.rs`). Not yet verified: that is the final pass (D-21). | P04.S01 |
| RUN-010 | Swarm restart policy | D | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: `restart_policy_swarm` is validated with 422 on save in `update_application` and applied to `TaskSpec.restart_policy` in `build_service_spec`, falling back to `ANY` only when empty. Not yet verified: that is the final pass (D-21). | P04.S01 |
| RUN-011 | Swarm placement constraints | DC | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: `placement_swarm` (constraints, preferences, max replicas, platforms) is validated with 422 on save and applied to `TaskSpec.placement` in `build_service_spec`. Not yet verified: that is the final pass (D-21). | P04.S01 |
| RUN-012 | Swarm update config | D | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: `update_config_swarm` is validated with 422 on save and applied to `ServiceSpec.update_config` in `build_service_spec`, using zero-downtime defaults only when empty. Not yet verified: that is the final pass (D-21). | P04.S01 |
| RUN-013 | Swarm rollback config | D | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: `rollback_config_swarm` is validated with 422 on save and applied to `ServiceSpec.rollback_config` in `build_service_spec`. Not yet verified: that is the final pass (D-21). | P04.S01 |
| RUN-014 | Swarm mode: replicated or global | D | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: `mode_swarm` (`replicated`, `global`, `replicated_job`, `global_job`) is validated with 422 on save and applied to `ServiceSpec.mode` in `build_service_spec`, defaulting to replicated `app.replicas` when empty. Not yet verified: that is the final pass (D-21). | P04.S01 |
| RUN-015 | Swarm service labels | D | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: `labels_swarm` is validated with 422 on save and applied to `ServiceSpec.labels` (and merged under `com.oxploy.*` on container labels) in `build_service_spec`. Not yet verified: that is the final pass (D-21). | P04.S01 |
| RUN-016 | Swarm network overrides | D | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: `network_swarm` is validated with 422 on save and overrides `TaskSpec.networks` in `build_service_spec` when non-empty. Not yet verified: that is the final pass (D-21). | P04.S01 |
| RUN-017 | Stop grace period | D | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: `stop_grace_period_swarm` is validated (`>= 0`, 422 otherwise) on save and applied to `TaskSpecContainerSpec.stop_grace_period` in `build_service_spec` (preserving `Some(0)`). Not yet verified: that is the final pass (D-21). | P04.S01 |
| RUN-018 | Ulimits | D | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: `ulimits_swarm` is validated with 422 on save and applied to `TaskSpecContainerSpec.ulimits` in `build_service_spec`. Not yet verified: that is the final pass (D-21). | P04.S01 |
| RUN-019 | Endpoint spec override | D | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: `endpoint_spec_swarm` is validated with 422 on save and overrides `ServiceSpec.endpoint_spec` in `build_service_spec`. Not yet verified: that is the final pass (D-21). | P04.S01 |
| RUN-020 | Custom command and args | DC | 🟡 | Implemented on 2026-12-03 in the commit of P04.S02: POSIX shell-word parser (`oxploy_domain::command::parse_command`, `parse_args_json`, `parse_args_str`) validates application and database `command`/`args` with 422 on unbalanced quotes at save time and splits them for Swarm `build_service_spec` and all six database container deploys (`db_deploy.rs`). Not yet verified: that is the final pass (D-21). | P04.S02 |
| RUN-021 | HTTP health checks: path, port, method, code, timing | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S03: added 14 `health_check_*` columns (`m20261203_000002_add_application_health_check.rs`), 422 validation and API exposure in `application.rs`, POSIX `CMD-SHELL` HTTP/command probe generation in `oxploy-domain::health_check`, and Swarm `HealthConfig` plus `ROLLBACK`/`START_FIRST` update monitor wiring in `deploy.rs`. Not yet verified: that is the final pass (D-21). | P04.S03 |
| RUN-022 | Standalone Docker runtime, no Swarm | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S04: added `RuntimeTarget::{Swarm, Standalone}` (`core/crates/oxploy-domain/src/types.rs`), `server.runtime_target` migration (`m20261203_000003_add_server_runtime_target.rs`), `ServerContext::runtime_target` and 422-validated server API fields, plus `match` dispatch in `deploy.rs` and application lifecycle endpoints (`delete`/`stop`/`start`/`reload`). Not yet verified: that is the final pass (D-21). | P04.S04 |
| RUN-023 | Zero-downtime updates on plain Docker | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S04: `deploy_standalone_container` (`core/crates/oxploy-jobs/src/deploy.rs`) starts the new container with Traefik Docker-provider labels on `oxploy-network`, waits for healthy (or a 5 s start period with a deploy-log warning when no health check is set), rolls back by removing the new container on failure, and stops/removes old containers only after readiness. Not yet verified: that is the final pass (D-21). | P04.S04 |
| RUN-024 | Named Docker networks per server (Coolify "destinations") | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S05: added `networkId` FK across applications, compose, and all six databases (`m20261203_000004_add_resource_network_id.rs`), 422 server+network target validation and API exposure on all resource routers, automatic reverse-proxy (`oxploy-traefik`/`oxploy-caddy`) join/rejoin on network create/import/resync/deploy/proxy-recreate, and isolated target-network attachment on Swarm, Standalone, Compose, and database deploys. Not yet verified: that is the final pass (D-21). | P04.S05 |
| RUN-025 | Deploy one app to several servers | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S07: added the `application_server` join table (`m20261203_000006_add_application_server.rs`, a `networkId` per server) with `GET`/`POST /applications/{id}/servers`, and `deployment.parentDeploymentId`; a deploy of an application with several servers, from the API, a token, a schedule, a task or a webhook, makes one deployment row and one job per server under one deployment, whose status is `error` with a reason naming each server that failed and each it was deployed to, while `GET /deployments/{id}` lists every server's own status and `/logs` shows every server's log. Stop, start, reload and delete act on every server, or on the one `?server_id=` names, and a failure on one server is answered with the outcome on each. Not yet verified: that is the final pass (D-21). | P04.S07 |
| RUN-026 | Custom Docker run options | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S06: added `custom_docker_run_options` on `application` and `allow_privileged_container_options` on `web_server_settings`, allow-listed shell-word parser in `oxploy_domain::container_options`, 422 gating for privileged or Swarm-unsupported flags, and structured Swarm/Standalone application in `deploy.rs`. Not yet verified: that is the final pass (D-21). | P04.S06 |
| RUN-027 | Custom labels | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S06: added `custom_labels` on `application` (accepting JSON object or newline `KEY=VALUE`, blocking reserved `com.oxploy.*` keys) and merged them into both Swarm service/container labels and Standalone container labels in `deploy.rs`. Not yet verified: that is the final pass (D-21). | P04.S06 |
| RUN-028 | Network aliases | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S06: added `custom_network_aliases` on `application` with DNS-alias validation in `oxploy_domain::container_options` and wired aliases onto Swarm `NetworkAttachmentConfig` and Standalone primary/extra network endpoints in `deploy.rs`. Not yet verified: that is the final pass (D-21). | P04.S06 |
| RUN-029 | GPU access | DC | 🟡 | Implemented on 2026-12-03 in the commit of P04.S06: added per-app `gpu_enabled`, `gpu_driver`, `gpu_count`, `gpu_device_ids`, and `gpu_options` columns, Standalone `HostConfig.device_requests` + NVIDIA env wiring, and Swarm `GenericResources` reservations (with 422 for Swarm-unsupported GPU options); `POST /settings/gpu/setup` continues to answer `501` while `GET /settings/gpu/status` runs the real `nvidia-smi` probe. Not yet verified: that is the final pass (D-21). | P04.S06 |
| RUN-030 | Sysbox runtime | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S06: added `oxploy_infra::server::sysbox` (`GET /servers/{id}/sysbox/status`, `POST /servers/{id}/sysbox/install` over `ServerContext`, `server.sysbox_installed`) and per-app `container_runtime` applied to Standalone `HostConfig.runtime` with 422 rejection on Swarm. Not yet verified: that is the final pass (D-21). | P04.S06 |
| RUN-031 | Stable container names | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S06: added `is_consistent_container_name_enabled` and `custom_container_name` on `application`, applying stable container naming (stopping old containers before replacement) on Standalone in `deploy.rs` and returning 422 on Swarm. Not yet verified: that is the final pass (D-21). | P04.S06 |
| RUN-032 | Live status reconciliation | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S08: a scheduler poll (`core/crates/oxploy-jobs/src/reconcile.rs`, every 30 s) groups applications, compose and databases by server, polls only the servers that have any through `ServerContext`, and writes `running`, `degraded`, `exited` or `restarting` to the status column when its meaning changes, leaving resources with a deployment in progress alone and sending the `container_status_changed` event. Verified 2026-12-10 on the Docker test bed: the write binds the status enum as its Postgres type through the entity's `ActiveModel` (a bare `Expr::value` binds text and Postgres refused it: `column "application_status" is of type application_status but expression is of type text` in the E2E server log), and the smoke's deploy, lifecycle and preview checks pass. | P04.S08 |
| RUN-033 | Restart-loop detection | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S08: restarts are counted per resource in `resource_status` (Docker's `RestartCount` on Standalone, new failed tasks on Swarm); at `web_server_settings.max_restart_count` (default 5, `0` turns it off) the poller takes the restart policy off the containers or scales the service to zero, writes `exited`, and sends the `restart_limit_reached` event once. Not yet verified: that is the final pass (D-21). | P04.S08 |
| RUN-034 | Mark running manually | D | ✅ | `POST /applications/{id}/mark-running` | — |
| RUN-035 | Deployment success means the container is running | DC | 🟡 | Implemented on 2026-12-03 in the commit of P04.S03: `wait_for_swarm_service_ready` (`core/crates/oxploy-jobs/src/deploy.rs`) monitors Swarm `update_status` and deployment-labelled tasks until desired replicas stay `RUNNING` continuously for 5 s before reporting `done`, failing with exit code, health check output, and container/service log tail on crash or rollback. Not yet verified: that is the final pass (D-21). | P04.S03 |
| RUN-036 | Pause and unpause containers and stacks | K | 🟡 | Implemented on 2026-12-03 in the commit of P04.S09: `POST /applications/{id}/pause` and `/unpause` (`?server_id=` acts on one server), `POST /compose/{id}/pause` and `/unpause`, and `POST /docker/containers/{id}/pause` and `/unpause` freeze and resume the containers of a Standalone server through `ServerContext`, write the new `paused` status (`m20261203_000008_add_paused_status.rs`) to the application or compose, and the status poller keeps a paused resource `paused`. A Swarm server, and a Swarm stack, answer `422` saying a Swarm service has no paused state. Not yet verified: that is the final pass (D-21). | P04.S09 |
| RUN-037 | Saved CPU and memory limits are returned by the API | DC | 🟡 | Implemented on 2026-12-03 in the commit of P04.S01: `ApplicationResponse` (`core/crates/oxploy-api/src/routers/application.rs`) now returns `cpu_limit`, `cpu_reservation`, `memory_limit`, `memory_reservation`, `replicas`, and all 11 `*_swarm` columns; all six database responses also return their resource limits. Not yet verified: that is the final pass (D-21). | P04.S01 |
| RUN-038 | Live status of preview deployments | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S10: the status poller (`core/crates/oxploy-jobs/src/reconcile.rs`) now loads preview deployments with the server of their application, finds a preview's containers by `com.oxploy.app-name=<app_name>` on Standalone or its `oxploy-<app_name>` Swarm service, and writes `running`, `degraded`, `exited`, `restarting` or `paused` to `preview_status`; a preview with a queued or running deploy job is left alone, and its restarts are counted under `preview_deployment` in `resource_status` with the same `max_restart_count` stop and notification as an application. Not yet verified: that is the final pass (D-21). | P04.S10 |
| RUN-039 | A deploy no longer overflows the server's worker stack | O | ✅ | Found on the Docker test bed 2026-12-10: the first `just e2e smoke` on a clean VM deployed the Docker-image application, and the server aborted with `thread 'tokio-rt-worker' has overflowed its stack`; the `app_image_deploy` scenario passed when the worker stack was raised to 32 MiB in the environment, so the async state machine of a deploy is deeper than the 2 MiB default. The CLI now builds its runtime with `thread_stack_size(16 MiB)` (`WORKER_STACK_BYTES` in `core/crates/oxploy-cli/src/main.rs`), and `just e2e app_image_deploy` passes on the VM with no environment override. | — |

## Steps

### P04.S01 — Apply all stored Swarm settings
- **Features:** DBS-016, RUN-007, RUN-009, RUN-010, RUN-011, RUN-012, RUN-013, RUN-014, RUN-015, RUN-016, RUN-017, RUN-018, RUN-019, RUN-037
- **Depends on:** P03.S02
- **Files:** `core/crates/oxploy-jobs/src/deploy.rs`
- **Refs:** `ref/dokploy/packages/server/src/utils/docker/utils.ts`
- **Do:** Extract a pure function `build_service_spec(app, mounts, ports, networks) -> ServiceSpec` from `create_or_update_swarm_service`. Read every column above, and use today's hardcoded values only when a column is empty. Reject malformed JSON at save time with a `422`, not at deploy time. Convert CPU strings to nano-CPUs and memory strings to bytes in `oxploy-domain`: the strings are in the units the admin form labels, cores (`0.5`) and megabytes (`256`), and `app_limits_applied` sends those and expects 500000000 NanoCPUs and 268435456 bytes on the running task. Do the same for database services, so limits apply there too. Return `cpu_limit` and `memory_limit` in an application's answer (RUN-037): the admin form prefills from them, and no answer carries them today. Snapshot-test the output for a full and an empty app. `implementation` (P00.S07) shows the shapes to parse: the deploy fields and JSON parsers in `oxploy-jobs/src/deploy.rs`, and mounts scoped by service type in `oxploy-api/src/routers/mount.rs`.
- **Acceptance:** `docker service inspect` shows each configured value. An empty app produces today's defaults. Malformed JSON returns 422.
- **Verify:** `cargo test -p oxploy-jobs build_service_spec && just e2e app_limits_applied`
- **Size:** L
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first with snapshot tests for full and empty apps on `build_service_spec`, 422 rejection of malformed Swarm JSON and bad limits on `PATCH /applications/{id}`, and `just e2e app_limits_applied` plus database container limit inspection.

### P04.S02 — Fix command and args
- **Features:** RUN-020
- **Depends on:** P04.S01
- **Do:** Parse with shell-word rules in `oxploy-domain`, reject unbalanced quotes with a `422`, and test against quoting edge cases. Apply the same parser to database args.
- **Acceptance:** `sh -c "echo hi && sleep 100"` runs as intended.
- **Verify:** `cargo test -p oxploy-domain command_parse && just e2e app_custom_command`
- **Size:** S
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first with unit tests in `oxploy-domain` (`command_parse`) covering quoting/escape edge cases and unbalanced-quote errors, 422 rejection on application and database save endpoints, and `just e2e app_custom_command` running `sh -c "echo hi && sleep 100"`.

### P04.S03 — HTTP health checks
- **Features:** RUN-021, RUN-035
- **Depends on:** P04.S01
- **Refs:** `ref/coolify/app/Models/Application.php`
- **Do:** Add columns for enabled, type (HTTP or command), method, scheme, host, port, path, expected code, response text, interval, timeout, retries and start period. Generate the container health check from these. On Swarm, wire it into the update monitor, so a failed new version does not replace the old one. Even without a health check, a deploy must wait for its tasks to reach running and stay there for a few seconds before it reports `done`. Report the container's exit code and log tail on failure.
- **Acceptance:** A new version that fails its health check leaves the old version serving, and marks the deployment failed. A container that exits at once reports `error`, never `done`.
- **Verify:** `just e2e app_bad_healthcheck_keeps_old app_crash_reports_error`
- **Size:** M
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first with unit tests on `oxploy_domain::health_check` (HTTP/cmd probe generation, status-code/response-text checks, 422 validation), migration append-only ledger check, and `just e2e app_bad_healthcheck_keeps_old app_crash_reports_error` verifying rollback keeps old version serving and crashing containers report `error` with exit code and log tail.

### P04.S04 — Standalone Docker runtime
- **Features:** RUN-022, RUN-023
- **Depends on:** P04.S03
- **Refs:** `ref/coolify/app/Jobs/ApplicationDeploymentJob.php`
- **Do:** Add a `RuntimeTarget` enum (`Swarm`, `Standalone`) per [D-07](../decisions.md#locked-decisions), set per server. Standalone rolling update: start the new container with proxy labels, wait for healthy, then stop the old one; on failure remove the new one. Without a health check, wait a fixed start period and warn in the deploy log. `RuntimeTarget` is an enum with a `match`, not a trait object. Proxy routing must work on both.
- **Acceptance:** Every scenario in P01.S03 passes on a server with Swarm disabled, including `app_redeploy_zero_downtime`.
- **Verify:** `OXPLOY_E2E_RUNTIME=standalone just e2e`
- **Size:** XL
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first with `OXPLOY_E2E_RUNTIME=standalone just e2e` (including `app_redeploy_zero_downtime`, bad-healthcheck rollback leaving the old container serving, no-healthcheck warning + 5 s wait, and proxy routing on both Swarm and Standalone).

### P04.S05 — Networks as deploy targets
- **Features:** RUN-024
- **Depends on:** P04.S04
- **Refs:** `ref/coolify/app/Models/StandaloneDocker.php`, `ref/coolify/app/Models/SwarmDocker.php`
- **Do:** Allow a resource to select a server plus a named network. The proxy joins that network automatically. Keep the word `network`, because `destination` already means an S3 target here.
- **Acceptance:** Apps on separate networks cannot reach each other by name. Both are reachable through the proxy.
- **Verify:** `just e2e network_isolation`
- **Size:** M
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first with `just e2e network_isolation` on both Swarm and Standalone runtimes verifying two apps on separate managed networks cannot resolve each other by name while both answer through Traefik, plus 422 rejection on cross-server `network_id` assignment.

### P04.S06 — Remaining container options
- **Features:** RUN-008, RUN-026, RUN-027, RUN-028, RUN-029, RUN-030, RUN-031
- **Depends on:** P04.S04
- **Refs:** `ref/coolify/app/Actions/Server/InstallSysbox.php`
- **Do:** Add columns and apply each option on both runtimes. Parse custom run options with an allow-list rather than passing raw strings to a shell. Options that cannot apply on Swarm return `422` with a reason. Sysbox installs per server, and the app chooses the runtime.
- **Acceptance:** Each option has a test that inspects the running container. A disallowed run option, such as `--privileged`, requires an explicit admin setting.
- **Verify:** `just e2e app_container_options`
- **Size:** L
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first with unit tests on `oxploy_domain::container_options` (allow-list parsing, `allow_privileged_container_options` gating for `--privileged`, Swarm 422 rejection), `just e2e app_container_options` inspecting running containers on Standalone and Swarm, and Sysbox status/install endpoints via `ServerContext`.

### P04.S07 — Deploy to several servers
- **Features:** RUN-025
- **Depends on:** P04.S05
- **Refs:** `ref/coolify/app/Actions/Application/StopApplicationOneServer.php`
- **Do:** Add an `application_server` join table. A deploy creates one job per server and groups them under one deployment. Show partial failure clearly. Stop, start and delete act on all servers, or on one when specified.
- **Acceptance:** One app runs on two nodes. One node failing is reported and does not hide the other's success.
- **Verify:** `just e2e two_node_multi_destination`
- **Size:** L
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first with `just e2e two_node_multi_destination`, a scenario the runner does not have yet: an application given node B through `POST /applications/{id}/servers` deploys to node A and node B with one job each under one deployment, a node that fails leaves that deployment `error` with a reason naming both nodes while the other node's part is `done` (`GET /deployments/{id}` and its `logs`), and `?server_id=` on stop, start, reload and delete acts on that node alone.

### P04.S08 — Status reconciliation
- **Features:** RUN-032, RUN-033
- **Depends on:** P03.S04
- **Refs:** `ref/coolify/app/Actions/Docker/GetContainersStatus.php`, `ref/coolify/app/Services/ContainerStatusAggregator.php`, `ref/coolify/app/Services/RestartCountTracker.php`
- **Do:** A per-server job polls every 30 seconds, skipping servers with no resources, and updates resource status (running, degraded, exited, restarting). It sends a notification on change. Stop automatic restarts past `max_restart_count`, and notify.
- **Acceptance:** `docker kill` on an app's container flips its status within 60 seconds. A crash-looping app stops and sends one notification.
- **Verify:** `just e2e status_reconcile restart_loop`
- **Size:** M
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first with the two scenarios, which the runner does not have yet, on Swarm and on Standalone: `docker kill` flips a status when the container stays down (restart policy `no`, or `max_restart_count` reached; a container Docker restarts by itself stays `running` and only raises its restart count), and a crash-looping app ends `exited`, stopped, with one notification.

### P04.S09 — Pause and unpause
- **Features:** RUN-036
- **Depends on:** P04.S04
- **Do:** Add pause and unpause for apps, compose stacks and single containers on Standalone. On Swarm, return `422` with a clear message, because Swarm has no paused service state.
- **Acceptance:** A paused app stops answering and resumes when unpaused. Status shows `paused`. A Swarm app gets `422`.
- **Verify:** `just e2e pause_unpause`
- **Size:** S
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first with a `pause_unpause` scenario, which the runner does not have yet: on Standalone an app answers through Traefik, stops after `POST /applications/{id}/pause`, reads `paused` right away and after a status poll, and answers again after `unpause`; a compose stack pauses and unpauses the same way; a Swarm app, a Swarm stack and a container on a Swarm server get `422`.

### P04.S10 — Status of preview deployments
- **Features:** RUN-038
- **Depends on:** P04.S08
- **Do:** Reconcile `preview_deployment.preview_status` the way P04.S08 reconciles an application: find the preview's containers by its `app_name` label, leave a preview whose deployment is in progress alone, and apply the restart limit to it.
- **Acceptance:** `docker kill` on a preview's container flips its status within 60 seconds.
- **Verify:** `just e2e status_reconcile`
- **Size:** S
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first with a `status_reconcile` scenario on a preview, on Swarm and on Standalone: `GET /preview-deployments/{id}` reads `running` after its deploy, flips to `exited` within 60 seconds of `docker kill` on its container, and goes `restarting` then `exited` with one `restart_limit_reached` notification when the container crash-loops; a preview whose deploy job is still queued or running keeps the status its deploy left.