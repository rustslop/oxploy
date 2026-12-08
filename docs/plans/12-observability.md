# P12 — Monitoring, logs and telemetry

**Depends on:** P00, P01, P02, P03, P13

**Goal:** see metrics and logs for every server, and send them elsewhere when wanted.

**Done means:** a remote server reports metrics through the agent, and logs reach each drain target in E2E.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| OBS-001 | Host metrics for the local server | DC | ✅ | `core/crates/oxploy-api/src/routers/monitoring.rs:37` | — |
| OBS-002 | Metrics history without a separate DB | D | ✅ | Rolling JSON sampler: `core/crates/oxploy-jobs/src/scheduler.rs:113` | — |
| OBS-003 | Container stats stream | DC | ✅ | `/ws/listen-docker-stats-monitoring/{id}` | — |
| OBS-004 | Container and deployment log streams | DC | ✅ | `core/crates/oxploy-api/src/ws.rs:469`, `core/crates/oxploy-api/src/ws.rs:690` | — |
| OBS-005 | Threshold alerts: CPU, memory | DC | ✅ | `core/crates/oxploy-jobs/src/monitoring.rs:98` | — |
| OBS-006 | Metrics for remote servers | DC | 🟡 | Implemented in the commit of P12.S01 on 2026-12-07: `oxploy-agent` (`core/crates/oxploy-agent`) reads the host and its containers every `interval_secs`, keeps each reading in `spool.jsonl` on its volume until the panel has taken it, and posts batches to `POST /agent/servers/{id}/metrics` (`ingest` in `core/crates/oxploy-api/src/routers/agent.rs`), which the panel keeps in memory (`oxploy_monitoring::agent::AgentMetrics`) and `GET /servers/{id}/metrics` answers with `source: "agent"`, or `source: "none"` and how to install one; the poll of `http://{ip}:{port}/metrics` is gone. Not yet verified: that is the final pass (D-21). | P12.S01 |
| OBS-007 | Metrics agent install on a server | DC | 🟡 | Implemented in the commit of P12.S01 on 2026-12-07: `POST /servers/{id}/agent/install`, `/agent/upgrade` and `DELETE /servers/{id}/agent?confirm=true` go through `ServerContext` to `install`, `upgrade` and `remove` (`core/crates/oxploy-infra/src/server/agent.rs`), which pull the image (`OXPLOY_AGENT_IMAGE`, else `ghcr.io/oxploy/agent:latest`, built by `core/crates/oxploy-agent/Dockerfile`), start `oxploy-agent` with the Docker socket read-only and a named buffer volume, replace an agent that is there, and remove it with its volume; the pull-model `POST /servers/{id}/setup-monitoring` is removed. Not yet verified: that is the final pass (D-21). | P12.S01 |
| OBS-008 | Agent token management | D | 🟡 | Implemented in the commit of P12.S01 on 2026-12-07: each install, upgrade and `POST /servers/{id}/agent/token/rotate` makes a random `oag_` token and keeps only its SHA-256 in `agentTokenHash` on `server` (`m20261207_000009_add_server_agent.rs`), answering the token once; `POST /servers/{id}/agent/token/revoke` with `confirm: true` clears it without asking the server, and `server_for_token` answers every failure of the bearer gate alike with `401`. Not yet verified: that is the final pass (D-21). | P12.S01 |
| OBS-009 | Per-container metrics history | DC | 🟡 | Implemented in the commit of P12.S02 on 2026-12-07: every reading of a container the panel takes, pushed by an agent to `POST /agent/servers/{id}/metrics` or read by the five-minute sampler of the panel's own host, goes to `ContainerHistory` (`core/crates/oxploy-monitoring/src/history.rs`): one file per server under `{data_dir}/metrics-history`, of 256 fixed slots holding a ring of 1440 readings of 48 bytes each, so a file is 17,753,096 bytes at most whatever an agent sends, known by the short id so the history survives a restart of the container and of the panel, answered for a day by `GET /servers/{id}/containers/metrics` and `GET /servers/{id}/containers/{container}/metrics` (`core/crates/oxploy-api/src/routers/metrics.rs`), and cleared by `POST /settings/clean-monitoring`. A batch the history cannot take is answered 500, so the agent keeps it and sends it again; upstream is `user.getContainerMetrics` and Coolify `SentinelMetricsClient`. Not yet verified: that is the final pass (D-21). | P12.S02 |
| OBS-010 | Fleet-wide metrics | C | 🟡 | Implemented in the commit of P12.S02 on 2026-12-07: `GET /monitoring/fleet` (`core/crates/oxploy-api/src/routers/metrics.rs`, on the shape of Coolify `FleetMetricsAggregator`) answers a row for every server with its latest CPU, memory, disk, load and container count where its agent pushed within three of its intervals and otherwise why it does not report, the host of the panel first and read when asked, and `totals` that add memory, disk and containers and average CPU over the servers that report; the admin Monitoring page shows the fleet and the readings of a container in plain tables (`admin/src/lib/pages/Monitoring.svelte`). Not yet verified: that is the final pass (D-21). | P12.S02 |
| OBS-011 | Access logs and request tracking | D | ✅ | `core/crates/oxploy-api/src/routers/monitoring.rs:241`; `POST /settings/requests/toggle` | — |
| OBS-012 | Log retention and cleanup | D | ✅ | `GET /settings/log-cleanup` | — |
| OBS-013 | Prometheus endpoint for Oxploy | O | 🟡 | Implemented in the commit of P12.S03 on 2026-12-07: `GET /metrics` (`core/crates/oxploy-api/src/routers/prometheus.rs`) answers the Prometheus text format behind the gate of an API key or a session that may read the settings, from `Metrics` (`core/crates/oxploy-monitoring/src/prometheus_endpoint.rs`, with `prometheus` 0.14 back in the workspace): requests are counted and timed per method, route pattern and status by `middleware/request_metrics.rs`, and on every scrape the `job` table is read into `oxploy_job_queue_depth{status}` and `oxploy_jobs{kind,status}`. Not yet verified: that is the final pass (D-21). | P12.S03 |
| OBS-014 | Log drain: Axiom | C | 🟡 | Implemented in the commit of P12.S04 on 2026-12-07: `oxploy-log-drain` (`core/crates/oxploy-infra/src/server/log_drain.rs`), a managed Fluent Bit container per server on the host network listening on `127.0.0.1:24224`, is started from `PUT /servers/{id}/log-drain` with a generated config whose `http` output sends to `/v1/ingest/{dataset}` of Axiom, the API token kept `enc:`-encrypted in the `logDrain` column of `server` and given to the container as its environment, never written to a file or an answer. Not yet verified: that is the final pass (D-21). | P12.S04 |
| OBS-015 | Log drain: New Relic | C | 🟡 | Implemented in the commit of P12.S04 on 2026-12-07: the same container with an `nrlogs` output whose `license_key` and `base_uri` come from its environment (`log_drain::generate`), `base_uri` defaulting to `https://log-api.newrelic.com/log/v1`, saved and started as Axiom is. Not yet verified: that is the final pass (D-21). | P12.S04 |
| OBS-016 | Log drain: CloudWatch | C | 🟡 | Implemented in the commit of P12.S04 on 2026-12-07: the same container with a `cloudwatch_logs` output (`region`, `log_group_name`, `log_stream_prefix`, `auto_create_group`, an optional `endpoint`), its access key id and secret access key `enc:`-encrypted on the row and passed as `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`; unlike Coolify, which uses the `awslogs` driver of Docker, this is a generated Fluent Bit config, as the Do text asks. Not yet verified: that is the final pass (D-21). | P12.S04 |
| OBS-017 | Log drain: custom Fluent Bit config | C | 🟡 | Implemented in the commit of P12.S04 on 2026-12-07: a custom config and its parsers file are taken only if `check_custom` (a translation of Coolify `ValidFluentBitConfig`) allows them: the classic sections, plugins named literally and none of `lua`, `wasm`, `exec`, `exec_wasi` and `file`; a service of a compose file with the label `com.oxploy.log-drain=true` is given the `fluentd` logging block when its compose deploys (`add_log_drain_to_compose`), and `PUT` with `kind: none` or `DELETE /servers/{id}/log-drain?confirm=true` removes the container. The label is honoured by the deploy of a compose alone: an application or a database gets no logging block, and nothing checks a config against the Fluent Bit image. Not yet verified: that is the final pass (D-21). | P12.S04 |
| OBS-018 | Telemetry providers: create, test, deploy, remove | D | 🟡 | Implemented in the commit of P12.S05 on 2026-12-07: `telemetry_provider` (`m20261207_000012_create_telemetry_provider.rs`) holds a provider of an organization of one of ten kinds (`otlp`, `loki`, `prometheus_remote_write`, `new_relic`, `influxdb`, `datadog`, `aws_cloudwatch`, `splunk_hec`, `elasticsearch`, `betterstack`; `core/crates/oxploy-infra/src/server/telemetry.rs`) with its keys `enc:`-encrypted, `telemetryProviderIds` on `server` names those a server sends to, and the eleven operations are `POST` and `GET /telemetry/providers`, `GET`, `PATCH` and `DELETE /telemetry/providers/{id}`, `POST /telemetry/providers/test`, `POST /telemetry/providers/{id}/test`, `GET /telemetry/providers/servers`, `PUT` and `DELETE /servers/{id}/telemetry`, and `GET /telemetry/providers/types` (`core/crates/oxploy-api/src/routers/telemetry_provider.rs`). A server sends from one `oxploy-telemetry` container, an OpenTelemetry Collector started from a generated config (`OXPLOY_OTEL_COLLECTOR_IMAGE` names the image) that reads the host and the containers and tails what they wrote, listening on no port. Not done yet: the connection test of `aws_cloudwatch` answers 501, since it needs a request signed with Signature V4; the permissions are those of `server`, since a resource type of its own would change the `rbac_matrix` snapshot; and `aws_cloudwatch` takes logs alone, since the collector has no exporter for CloudWatch metrics. Not yet verified: that is the final pass (D-21). | P12.S05 |
| OBS-019 | Traffic analytics with GeoIP (data) | C | 🟡 | Implemented in the commit of P12.S06 on 2026-12-08: every minute `TrafficCollector` (`core/crates/oxploy-jobs/src/traffic.rs`) reads, through the `ServerContext` of each server that turned analytics on, what its Traefik wrote to `traefik/dynamic/access.log`, finds the resource of a request by its host among the domains of every application and compose, and keeps hourly rows of requests, status classes, bytes, hosts, paths, countries and visitors in `traffic_rollup` (`m20261207_000013_create_traffic_rollup.rs`, with the settings in `server_traffic`), the closed hours being added up into daily rows and rows kept 30 days hourly and 365 daily (`oxploy_monitoring::traffic`); `PUT /servers/{id}/traffic` turns analytics on by writing the `accessLog` block into `traefik.yml` and starting Traefik again, and `GET /servers/{id}/traffic`, `GET /applications/{id}/traffic` and `GET /compose/{id}/traffic` (`core/crates/oxploy-api/src/routers/traffic.rs`) answer the settings and the overview, series and top lists. A visitor is an HMAC under `OXPLOY_DATA_KEY` unless `ip_mode` is `full` or `off`, so no address is stored by default, and a country comes from the MaxMind database the user puts under `{data_dir}/geoip`, read with `maxminddb` and shipped by nobody. A Caddy server is counted as well since P12.S09 (OBS-025). Not yet verified: that is the final pass (D-21). | P12.S06 |
| OBS-020 | Overview: services, backups, domains | D | 🟡 | Implemented in the commit of P12.S03 on 2026-12-07: `GET /overview/services`, `/overview/backups` and `/overview/domains` (`core/crates/oxploy-api/src/routers/overview.rs`) answer the three views upstream has: every service of the eight kinds and of the engine path with its status, server, project, environment and last deploy; the latest 500 runs of backups and of volume backups with destination and service; and every domain with the application or compose that serves it, each view cut to one organization by `organization_id`. `GET /overview` keeps answering the counts of the stat cards. Not yet verified: that is the final pass (D-21). | P12.S03 |
| OBS-021 | Scheduled tasks on containers or hosts | DC | ✅ | `core/crates/oxploy-api/src/routers/schedule.rs:324` | — |
| OBS-022 | Schedule run history | DC | 🟡 | Implemented in the commit of P12.S03 on 2026-12-07: `schedule_execution` (`m20261207_000010_create_schedule_execution.rs`) holds one row for each run the cron of a schedule fired for, written `running` when the run starts (`oxploy_jobs::schedule_history::start`) and finished with its exit code, its error and what it wrote cut at 64 KiB to a stream (`finish`), a schedule keeping its newest 100 runs, and `GET /schedules/{id}/executions` lists them. A manual run of an application or compose schedule queues a redeploy and writes no row. Not yet verified: that is the final pass (D-21). | P12.S03 |
| OBS-023 | Per-app health monitor with history and auto-restart | TY | 🟡 | Implemented in the commit of P12.S07 on 2026-12-08: every 15 seconds `AppHealthMonitor` (`core/crates/oxploy-jobs/src/app_health.rs`) checks each application that has a row in `application_health_monitor` (`m20261208_000001_add_application_health_monitor.rs`) and whose `interval_secs` have passed, asking the endpoint its own `health_check_*` columns describe, or its command, by running the probe `generate_health_check` makes inside a running container of the application through the `ServerContext` of its server, since the panel cannot reach the port of a container on another host (D-05); each check is a row of `application_health_result` (`healthy`, `unhealthy`, or `unknown`, which counts for nothing: a container that is missing, starting or without `curl` and `wget`), an application keeping its newest 1000, and after `failure_threshold` failures in a row it is restarted (its containers on Standalone, a forced rolling update of its service on Swarm) and the `app_unhealthy` event is sent (`appUnhealthy` on `notification`), at most `max_restarts` times while it keeps failing, when the monitor stops and tells the channels once, the counts kept in the row of the policy so a panel started again does not forget them. `PUT` and `GET /applications/{id}/health-monitor` save and answer the policy and the counts, `GET /applications/{id}/health-monitor/results` lists the checks and `DELETE /applications/{id}/health-monitor?confirm=true` forgets them (`core/crates/oxploy-api/src/routers/app_health.rs`). Not done yet: on a Swarm of several nodes an application whose task runs on a node the panel does not reach is `unknown` and never restarted, and no page edits a policy or lists the checks. Not yet verified: that is the final pass (D-21). | P12.S07 |
| OBS-024 | CPU of the panel host measured, not averaged since boot | O | 🟡 | Implemented in the commit of P12.S08 on 2026-12-08: `collect_host` (`core/crates/oxploy-monitoring/src/metrics.rs`) reads the one `sysinfo::System` the panel keeps (`HostSampler`, behind a mutex of the whole process): it takes a sample now and measures it against the one before, waiting the rest of `sysinfo::MINIMUM_CPU_UPDATE_INTERVAL` where a reading comes sooner, since sysinfo takes no sample before that. It is `async` now, and `GET /monitoring/host`, `POST /monitoring/test-alert`, the threshold check of `run_monitoring_sample` (`core/crates/oxploy-jobs/src/monitoring.rs`) and the local row of `GET /monitoring/fleet` await it. Not yet verified: that is the final pass (D-21). | P12.S08 |
| OBS-025 | Traffic analytics for a Caddy server | C | 🟡 | Implemented in the commit of P12.S09 on 2026-12-08: `access_log` on `ProxyAppRoutes` (`core/crates/oxploy-proxy/src/lib.rs`) says whether the server counts its access log, read from `server_traffic` where the routes are built (`access_log_on`, `core/crates/oxploy-jobs/src/proxy_routes.rs`), and the renderer of Caddy writes a `log` directive with `output file /etc/caddy/access.log`, which is `{data_dir}/caddy/access.log` on the host, in every site of such a server, the redirect and `404` sites included (`log_directive`, `core/crates/oxploy-caddy/src/routes.rs`), as JSON through `format filter { wrap json }`, which leaves the headers of the request out as the `accessLog` block of Traefik does. `PUT /servers/{id}/traffic` no longer answers `422` for Caddy: it writes every site file again with or without the directive through `write_all` of the reconcile (`set_site_logs`), has Caddy reload through its admin API (`reload_proxy`) and counts from the end of the log, and where Caddy refuses the files they are written back as they were; the collector reads that file for a Caddy server with `TrafficEvent::from_caddy_line` (`request.host`, `request.uri`, `status`, `size`, `duration`, `client_ip`, and `bytes_read` for the bytes of the request). Not done: a server switched to Traefik while its analytics are on gets no `accessLog` block (OBS-029, P12.S13). Not yet verified: that is the final pass (D-21). | P12.S09 |
| OBS-026 | The access log toggle makes Traefik write the log | D | ❌ | `toggle_requests` (`core/crates/oxploy-api/src/routers/settings.rs:1508`) only makes or removes an empty `traefik/dynamic/access.log`, and nothing else writes an `accessLog` block into `traefik.yml` (`default_main_config_yaml`, `core/crates/oxploy-traefik/src/setup.rs:308`), so `GET /monitoring/access-logs` shows only what a log the admin configured by hand wrote. Found while P12.S06 was implemented, which turns the log on for analytics alone | P12.S10 |
| OBS-027 | Visitor address behind a CDN or reverse proxy | C | ❌ | A visitor is Traefik's `ClientHost`, the address of the peer (`TrafficEvent::from_traefik_line`, `core/crates/oxploy-monitoring/src/traffic.rs:264`), and the `accessLog` block drops every header, so behind Cloudflare or another proxy every visitor is that proxy; Coolify `TrafficIpMode` resolves the real visitor there. Found while P12.S06 was implemented | P12.S11 |
| OBS-028 | CPU of a container of the panel host measured, not averaged since its start | O | ❌ | `collect_one` (`core/crates/oxploy-monitoring/src/metrics.rs`) asks Docker for one-shot stats (`stream(false).one_shot(true)`), one reading with no second cycle to measure against, so `calculate_cpu_percent` falls back to dividing the whole CPU time of the container by the whole time of the host, as `test_calculate_cpu_percent_no_prcpu` shows; the agent's `read_one` (`core/crates/oxploy-agent/src/sampler.rs`) refuses one-shot for that reason. So the five-minute sampler, which feeds the rolling samples of a container and the history of the local server (OBS-002, OBS-009), and the stats of the tasks of a Swarm service (`core/crates/oxploy-api/src/routers/swarm.rs`) answer the average since the container started. Found while P12.S08 was implemented, which fixes the host alone; read from the code, not run on Docker | P12.S12 |
| OBS-029 | Traffic analytics follow a switch of proxy | C | ❌ | A server whose analytics are on, switched from Caddy to Traefik, gets no `accessLog` block in its `traefik.yml`, since the switch (`core/crates/oxploy-api/src/routers/proxy_sync.rs`) writes the first config and the routes of the new proxy alone, so nothing is logged; the other way round the sites get their `log` directive from the saved setting, but `server_traffic.log_offset` still counts bytes of the other proxy's log. Found while P12.S09 was implemented; read from the code, not run on Docker | P12.S13 |

## Steps

### P12.S01 — Oxploy agent for metrics
- **Features:** OBS-006, OBS-007, OBS-008
- **Depends on:** P03.S01
- **Refs:** `ref/dokploy/apps/monitoring`, `ref/coolify/app/Actions/Server/StartSentinel.php`, `ref/coolify/app/Jobs/CheckAndStartSentinelJob.php`, `ref/temps/crates/temps-node-agent`
- **Do:** Per [D-04](../decisions.md#locked-decisions), build `oxploy-agent`: a small static Rust binary and container that samples host and container metrics, buffers locally and pushes them to the panel over HTTPS with a per-server token. A push design works through NAT and needs no open port. Install, upgrade and remove through `ServerContext`. The agent is optional: every other feature works without it. Komodo's and Pier's agent code is copyleft and is not used. A draft of the token endpoint is on `implementation` (P00.S07).
- **Acceptance:** With the agent on node B, its CPU and memory appear within 60 seconds. Stopping the panel for 5 minutes loses no samples, within the buffer limit. A revoked token gets 401.
- **Verify:** `just e2e two_node_agent_metrics`
- **Size:** L
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that the `two_node_agent_metrics` scenario, not written yet, builds the agent image from `core/crates/oxploy-agent/Dockerfile` and names it in `OXPLOY_AGENT_IMAGE`, then that the CPU and memory of node B reach `GET /servers/{id}/metrics` within 60 seconds, that five minutes without the panel lose no sample, and that a revoked token gets 401.

### P12.S02 — Container and fleet metrics
- **Features:** OBS-009, OBS-010
- **Depends on:** P12.S01
- **Refs:** `ref/coolify/app/Services/SentinelMetricsClient.php`, `ref/coolify/app/Services/FleetMetricsAggregator.php`
- **Do:** Store per-container history with retention, in a compact form with a size cap. Add a fleet endpoint that returns totals and per-server values. Plain tables only in the UI for now. Drafts of the container and server metrics routes are on `implementation` (P00.S07).
- **Acceptance:** A container's history survives restarts. Storage stays under its cap in a soak test.
- **Verify:** `just e2e container_metrics_history`
- **Size:** M
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that the `container_metrics_history` scenario, not written yet, posts readings of one container to `POST /agent/servers/{id}/metrics` with a `data_dir` the panel can write, restarts the panel and the container, and reads them back from `GET /servers/{id}/containers/{container}/metrics`, then that a soak of many readings leaves the file under `{data_dir}/metrics-history` at or under `ContainerHistory::cap_bytes()`.

### P12.S03 — Panel metrics, overview and schedule history
- **Features:** OBS-013, OBS-020, OBS-022
- **Depends on:** P02.S03
- **Do:** Add an authenticated Prometheus endpoint with request, job and queue metrics, or remove the dependency if it is not worth it. Split the overview into the three upstream views. Add a `schedule_execution` table, written for each run, with output truncated at a limit. `prometheus_endpoint.rs` and `collector.rs` from P00.S07 are the starting point; add the token gate and a queue-depth metric.
- **Acceptance:** `/metrics` needs a token and reports queue depth. A schedule run leaves a row with its output.
- **Verify:** `just e2e panel_metrics schedule_history`
- **Size:** S
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that `GET /metrics` without a token is `401` and with one shows `oxploy_job_queue_depth` rise with a queued job, then that a schedule fired by its cron leaves a row with its output at `GET /schedules/{id}/executions`.

### P12.S04 — Log drains
- **Features:** OBS-014, OBS-015, OBS-016, OBS-017
- **Depends on:** P03.S04
- **Refs:** `ref/coolify/app/Actions/Server/StartLogDrain.php`, `ref/coolify/app/Actions/Server/StopLogDrain.php`
- **Do:** Run a managed Fluent Bit container per server, generating config for Axiom, New Relic, CloudWatch and a custom config. Encrypt keys at rest. Add a per-resource enable toggle using labels.
- **Acceptance:** Logs reach a fake HTTP sink for each generated config. Disabling removes the container. Keys never appear in logs.
- **Verify:** `just e2e log_drains`
- **Size:** M
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Not done yet: the label `com.oxploy.log-drain=true` is honoured by the deploy of a compose alone, so an application or a database gets no logging block, and no page edits the settings. Check first that the `log_drains` scenario, not written yet, saves each of the four kinds to a server that reaches a fake HTTP sink (`OXPLOY_FLUENT_BIT_IMAGE` names the image, `cloudwatch.endpoint` the sink of CloudWatch), that a container of a service that opted in reaches it and one that did not stays out, that `kind: none` removes the container, and that no key is in the log of the panel or of a drain that stops at once.

### P12.S05 — Telemetry providers
- **Features:** OBS-018
- **Depends on:** P12.S04
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/telemetry-provider.ts`
- **Do:** Add the provider table and the 11 operations: CRUD, test connection before and after saving, per-server status, deploy, remove, and list types. Deploy an OpenTelemetry Collector container per server.
- **Acceptance:** A collector deployed on a server forwards metrics to a fake OTLP endpoint.
- **Verify:** `just e2e telemetry_provider`
- **Size:** M
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that the `telemetry_provider` scenario, not written yet, starts a collector from an `otlp` provider whose endpoint is a fake OTLP sink and sees a `POST` on its `/v1/metrics`; the generated config (`telemetry::generate`) has never been run through a collector, so `validate` it for each kind before anything else, then that no key is in the log of the panel or of a collector that stops at once.

### P12.S06 — Traffic analytics data
- **Features:** OBS-019
- **Depends on:** P12.S01
- **Refs:** `ref/coolify/app/Actions/Server/ConfigureTrafficAnalytics.php`, `ref/coolify/app/Services/TrafficAnalyticsAggregator.php`, `ref/coolify/app/Enums/TrafficIpMode.php`
- **Do:** Aggregate proxy access logs per resource into hourly and daily rollups: requests, status codes, top paths, top countries. GeoIP is optional, and the database is downloaded by the user because of its license. Respect an IP-privacy mode, with hashing as the default. API only for now.
- **Acceptance:** Generated traffic shows correct rollups. Raw IPs are not stored in the default mode. Retention prunes old rows.
- **Verify:** `cargo test -p oxploy-monitoring traffic_`
- **Size:** L
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `traffic_` unit tests, not written yet, feed generated Traefik lines through `LineReader::read` and `Rollup` and find the right counts per hour and day and no address in any row of the default mode, then, against Postgres, that the upsert adds a second read of one hour to the first, that a day is folded once and that `prune` deletes what is past retention.

### P12.S07 — Application health monitor
- **Features:** OBS-023
- **Depends on:** P03.S02
- **Do:** Poll each app's health endpoint from the panel. Store results with a retention limit. After a configurable number of failures, restart the app and raise an alert, with a limit so it cannot restart forever.
- **Acceptance:** A failing app restarts once per policy, then stops and alerts at the limit. Results are listed through the API.
- **Verify:** `just e2e app_health_monitor`
- **Size:** M
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `app_health_monitor` scenario, not written yet, deploys on Standalone an application with curl in its image whose path fails, saves `failure_threshold: 2, max_restarts: 1`, and reads one check with `restarted: true` and one `app_unhealthy` message, then a check with `limit_reached: true` and the message of the limit, and no second restart.

### P12.S08 — CPU of the panel host from two samples
- **Features:** OBS-024
- **Depends on:** P12.S02
- **Do:** `collect_host` builds a fresh `sysinfo::System` and refreshes its CPU once, which measures the average since boot. Keep one `System` in the panel and read it from two samples `MINIMUM_CPU_UPDATE_INTERVAL` apart, as the agent's sampler does, so that `GET /monitoring/host`, the threshold check and the local row of the fleet answer the CPU in use.
- **Acceptance:** `GET /monitoring/host` answers a CPU usage that rises and falls with a load started and stopped between two calls.
- **Verify:** `cargo test -p oxploy-monitoring collect_host`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that a `collect_host` test, not written yet, reads around a load and sees the reading rise where the average since boot does not, then that `GET /monitoring/host` answers a usage that rises and falls with a load started and stopped between two calls.

### P12.S10 — The access log toggle configures Traefik
- **Features:** OBS-026
- **Depends on:** P12.S06
- **Do:** Make `POST /settings/requests/toggle` turn the access log of Traefik on and off on the host of the panel, as `oxploy_jobs::traffic::set_access_log` does for a server: write the `accessLog` block into `traefik.yml`, start Traefik again, and answer what became of it. Creating an empty file alone answers `501` until then.
- **Acceptance:** After the toggle, a request to an application shows in `GET /monitoring/access-logs`.
- **Verify:** `just e2e access_log_toggle`
- **Size:** S

### P12.S11 — Visitor address behind a CDN or reverse proxy
- **Features:** OBS-027
- **Depends on:** P12.S06
- **Refs:** `ref/coolify/app/Enums/TrafficIpMode.php`
- **Do:** Let the admin name the trusted proxies of a server, make Traefik take the forwarded address from them alone (`forwardedHeaders.trustedIPs`) and keep that header in its access log, and read the visitor from it where the peer is one of them. Until then the peer is the visitor.
- **Acceptance:** Behind a trusted proxy the visitor is the client's address, and from anywhere else the header is ignored.
- **Verify:** `cargo test -p oxploy-monitoring traffic_`
- **Size:** S

### P12.S09 — Traffic analytics for a Caddy server
- **Features:** OBS-025
- **Depends on:** P12.S06
- **Refs:** `ref/coolify/app/Actions/Server/ConfigureTrafficAnalytics.php`
- **Do:** Render a `log` directive with `output file` and `format json` in each site of a Caddy server whose traffic analytics are on, read its lines from `{data_dir}/caddy/access.log` (Caddy names its fields `request.host`, `request.uri`, `status`, `size`, `duration` and `client_ip`), and make `PUT /servers/{id}/traffic` turn it on and off with a reload where it answers `422` now.
- **Acceptance:** Traffic to an application on a Caddy server shows in `GET /applications/{id}/traffic`.
- **Verify:** `cargo test -p oxploy-monitoring traffic_`
- **Size:** M
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that Caddy 2.8 or later takes a site file with the `log` directive as written, then that a request to an application on a Caddy server reaches `GET /applications/{id}/traffic` once its hour has closed.

### P12.S12 — CPU of a container of the panel host from two samples
- **Features:** OBS-028
- **Depends on:** P12.S01
- **Do:** Read the containers of the panel host as the agent's `Sampler` reads them: `collect_one` asks Docker for a reading of two samples (`stream(false)` without `one_shot`, about a second a container), and `calculate_cpu_percent` keeps the difference against `precpu_stats` alone and no longer divides the whole time of a container by the whole time of the host, so that the rolling samples, the history of the local server and the stats of the tasks of a Swarm service answer the CPU in use.
- **Acceptance:** A container that is idle after a minute of load shows the load in a reading taken during it and next to nothing in one taken after.
- **Verify:** `just e2e container_cpu_usage`
- **Size:** S

### P12.S13 — Traffic analytics follow a switch of proxy
- **Features:** OBS-029
- **Depends on:** P12.S09
- **Do:** When a server whose traffic analytics are on changes its proxy, write the access log into the configuration of the new one as `PUT /servers/{id}/traffic` does, before its container starts, and count the log of the new proxy from its end, so no offset into the log of the other is kept.
- **Acceptance:** After a switch with analytics on, requests show in `GET /applications/{id}/traffic` for the new proxy, and none of the old proxy's log is counted.
- **Verify:** `just e2e proxy_switch_traffic`
- **Size:** S
